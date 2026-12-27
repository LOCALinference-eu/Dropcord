//! Uložené nastavení, párování a správa zařízení za běhu. Vše přes skutečný relay.

mod common;

use std::time::Duration;

use common::*;
use dropcord_core::*;

const MINUTE: Duration = Duration::from_secs(60);

struct Setup {
    relay: TestRelay,
    engine: FakeEngine,
    store: HostStore,
    clients: ClientStore,
    _dir: tempfile::TempDir,
}

impl Setup {
    async fn new() -> Self {
        let (relay, engine) = (TestRelay::start().await, FakeEngine::start().await);
        let dir = tempfile::tempdir().unwrap();
        let store = HostStore::new(dir.path().join("host"));
        let mut server = Relay::new(relay.network.relay.url.as_str()).unwrap();
        server.token = Some(TOKEN.into());
        let mut settings = HostSettings::new("Hostitel".into(), server, engine.addr);
        // Testy nesmí záviset na tom, zda počítač běží na baterii.
        settings.share_on_battery = true;
        store.update_or_create(|saved| Ok(saved.insert(settings).parallel)).unwrap();
        let clients = ClientStore::new(dir.path().join("client"));
        Self { relay, engine, store, clients, _dir: dir }
    }

    async fn host(&self) -> StoredHost {
        self.store.start(self.relay.options()).await.unwrap()
    }

    /// Odkaz projde textem, jako by ho uživatel zkopíroval.
    fn invite(&self, name: &str, policy: Policy) -> Invite {
        let device = Device { name: name.into(), policy };
        self.store.invite(device, MINUTE).unwrap().to_string().parse().unwrap()
    }

    async fn pair(&self, invite: &Invite) -> Result<String> {
        self.clients.pair(invite, None, Some(LOCAL), &self.relay.options()).await
    }

    async fn connect(&self, name: &str) -> Client {
        let saved = &self.clients.hosts().unwrap()[name];
        let config = self.clients.config(saved, &self.relay.options()).unwrap();
        let client = Client::start(config).await.unwrap();
        reach(client.status(), "připojení", |s| matches!(s.host, HostLink::Connected(_))).await;
        client
    }
}

#[tokio::test]
async fn link_pairs_one_device_and_the_pairing_lasts() {
    let setup = Setup::new().await;
    let host = setup.host().await;
    let only = Policy::new(Models::Only(["maly".to_owned()].into()));
    let invite = setup.invite("petr", only);

    assert_eq!(setup.pair(&invite).await.unwrap(), "Hostitel");
    assert!(matches!(setup.pair(&invite).await, Err(Error::InviteRefused)));
    assert_eq!(setup.clients.hosts().unwrap().len(), 1);

    let client = setup.connect("Hostitel").await;
    assert_eq!(chat(client.local_addr(), "maly").await.status, 200);
    assert_eq!(chat(client.local_addr(), "velky").await.status, 404);
    client.shutdown().await;
    host.shutdown().await.unwrap();

    // Po restartu obou stran už odkaz není potřeba a spotřeba zůstala.
    let host = setup.host().await;
    let used = host.status().borrow().devices.values().map(|d| d.usage.requests).sum::<u64>();
    assert_eq!(used, 1);
    let client = setup.connect("Hostitel").await;
    assert_eq!(chat(client.local_addr(), "maly").await.status, 200);

    // Obě strany vidí stejnou spotřebu, klient jen svoji.
    let spent = |history: History| -> Vec<_> {
        history.last(1).into_iter().map(|row| (row.model, row.usage)).collect()
    };
    let expected =
        [("maly".to_owned(), Usage { requests: 2, input_tokens: 20, output_tokens: 10 })];
    tokio::time::timeout(Duration::from_secs(20), async {
        while spent(setup.clients.history().unwrap()) != expected {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("spotřeba u klienta");
    assert_eq!(spent(setup.store.history().unwrap()), expected);
}

#[tokio::test]
async fn apps_see_whose_model_it_is_and_a_new_name_at_once() {
    let setup = Setup::new().await;
    let host = setup.host().await;
    setup.pair(&setup.invite("petr", everything())).await.unwrap();
    let client = setup.connect("Hostitel").await;
    let model = async || {
        let list = get(client.local_addr(), "/v1/models").await;
        let list: serde_json::Value =
            serde_json::from_str(list.text.split_once("\r\n\r\n").unwrap().1).unwrap();
        let auto = list["data"].as_array().unwrap().iter().find(|model| model["id"] == "auto");
        let auto = auto.unwrap().clone();
        (auto["name"].as_str().unwrap().to_owned(), auto["root"].as_str().unwrap().to_owned())
    };

    let (name, root) = model().await;
    assert_eq!(name, format!("{root} (Hostitel)"));
    setup.clients.rename("Hostitel", "Práce").unwrap();
    assert_eq!(model().await, (format!("{root} (Práce)"), root.clone()));
    assert_eq!(chat(client.local_addr(), "maly").await.status, 200);

    // Po výpadku model v nabídce zůstane, je u něj ale vidět proč nejde použít.
    host.shutdown().await.unwrap();
    reach(client.status(), "konec spojení", |s| s.offer == Offer::Unknown).await;
    assert_eq!(model().await, (format!("OFFLINE {root} (Práce)"), root.clone()));
    assert_eq!(local_offer(client.local_addr()).await.unwrap().0, Offer::Unknown);
    let _host = setup.host().await;
    reach(client.status(), "nové spojení", |s| s.offer != Offer::Unknown).await;
    assert_eq!(model().await, (format!("{root} (Práce)"), root));
}

#[tokio::test]
async fn sandbox_link_works_again_until_the_device_is_removed() {
    let setup = Setup::new().await;
    let host = setup.host().await;
    let invite = setup.invite("sandbox", Policy::new(Models::All));
    let options = setup.relay.options();

    // Dva čerstvé sandboxy po sobě, žádný nic neuložil.
    for _ in 0..2 {
        let config = invite.temporary(LOCAL, &options).await.unwrap();
        let client = Client::start(config).await.unwrap();
        assert_eq!(chat(client.local_addr(), "maly").await.status, 200);
        client.shutdown().await;
        assert_eq!(host.status().borrow().devices.len(), 1);
    }
    assert!(setup.clients.hosts().unwrap().is_empty());
    // Cizí zařízení použitý odkaz nevyužije.
    assert!(matches!(setup.pair(&invite).await, Err(Error::InviteRefused)));

    let remove = |settings: &mut HostSettings| {
        settings.devices.clear();
        Ok(())
    };
    setup.store.update(remove).unwrap();
    assert!(matches!(invite.temporary(LOCAL, &options).await, Err(Error::InviteRefused)));
}

#[tokio::test]
async fn running_host_follows_the_saved_settings() {
    let setup = Setup::new().await;
    let _host = setup.host().await;
    setup.pair(&setup.invite("petr", everything())).await.unwrap();
    let client = setup.connect("Hostitel").await;
    let addr = client.local_addr();
    assert_eq!(chat(addr, "maly").await.status, 200);

    let pause = |paused| {
        let change = |settings: &mut HostSettings| {
            settings.device_mut("petr")?.policy.paused = paused;
            Ok(())
        };
        setup.store.update(change).unwrap();
        tokio::time::sleep(Duration::from_millis(1500))
    };
    pause(true).await;
    let paused = chat(addr, "maly").await;
    assert_eq!(paused.status, 403);
    assert!(paused.text.contains("device_paused"));
    assert_eq!(get(addr, "/v1/models").await.status, 403);
    pause(false).await;
    assert_eq!(chat(addr, "maly").await.status, 200);

    setup.store.update(|settings| settings.remove_device("petr")).unwrap();
    reach(client.status(), "odebrané zařízení", |s| s.host == HostLink::Denied).await;
}

#[tokio::test]
async fn broken_settings_keep_the_last_valid_state() {
    let setup = Setup::new().await;
    let host = setup.host().await;
    setup.pair(&setup.invite("petr", everything())).await.unwrap();
    let client = setup.connect("Hostitel").await;

    let path = setup.store.dir().join("host.json");
    let valid = std::fs::read(&path).unwrap();
    std::fs::write(&path, "{").unwrap();
    reach(host.status(), "ohlášená chyba", |s| s.problem.is_some()).await;
    assert_eq!(chat(client.local_addr(), "maly").await.status, 200);
    std::fs::write(&path, valid).unwrap();
    reach(host.status(), "opravené nastavení", |s| s.problem.is_none()).await;
}

#[tokio::test]
async fn pairing_problems_are_explained() {
    let setup = Setup::new().await;
    let invite = setup.invite("petr", everything());
    // Hostitel ještě neběží. Odkaz se tím nespotřebuje.
    assert!(matches!(setup.pair(&invite).await, Err(Error::HostUnreachable)));

    let _host = setup.host().await;
    assert!(setup.store.is_running());
    let second = setup.store.start(setup.relay.options()).await;
    assert!(matches!(second, Err(Error::AlreadyRunning)));

    let change = |settings: &mut HostSettings| Ok(settings.relay.token.replace("spatny".into()));
    setup.store.update(change).unwrap();
    let wrong_token = setup.invite("jana", everything());
    assert!(matches!(setup.pair(&wrong_token).await, Err(Error::RelayDenied)));
    assert!(setup.pair(&invite).await.is_ok());
}

#[tokio::test]
async fn host_without_saved_settings_refuses_pairing() {
    let setup = Setup::new().await;
    let invite = setup.invite("petr", everything());
    let key = load_or_create_key(&setup.store.dir().join("host.key")).unwrap();
    let _host = setup.relay.host(&key, setup.engine.engine(), &[]).await;
    assert!(matches!(setup.pair(&invite).await, Err(Error::InviteRefused)));
}

#[tokio::test]
async fn engine_models_are_listed() {
    let engine = FakeEngine::start().await;
    *engine.models.lock().unwrap() = vec![("maly", "loaded"), ("velky", "unloaded")];
    let models = engine.engine().models().await.unwrap();
    let models: Vec<_> = models.iter().map(|m| (m.name.as_str(), m.loaded)).collect();
    assert_eq!(models, [("maly", Some(true)), ("velky", Some(false))]);
}

#[tokio::test]
async fn client_sees_the_model_and_its_changes() {
    let setup = Setup::new().await;
    let load = |models: &[(&'static str, &'static str)]| {
        *setup.engine.models.lock().unwrap() = models.to_vec();
    };
    load(&[("maly", "loaded"), ("velky", "unloaded")]);
    let host = setup.host().await;
    setup.pair(&setup.invite("petr", Policy::new(Models::auto()))).await.unwrap();
    let client = setup.connect("Hostitel").await;
    let shows = |name: &'static str| move |s: &ClientStatus| matches!(&s.offer, Offer::Model(m) if m.id == "auto" && m.name == name);
    reach(client.status(), "první model", shows("maly")).await;
    load(&[("maly", "unloaded"), ("velky", "loaded")]);
    reach(client.status(), "vyměněný model", shows("velky")).await;
    load(&[("maly", "unloaded"), ("velky", "unloaded")]);
    reach(client.status(), "nic načteného", |s| s.offer == Offer::Nothing).await;

    let pause = |settings: &mut HostSettings| {
        settings.device_mut("petr")?.policy.paused = true;
        Ok(())
    };
    setup.store.update(pause).unwrap();
    reach(client.status(), "pozastavení", |s| matches!(s.offer, Offer::Refused(_))).await;
    // Dotazy na model nejsou požadavky, do limitů se nepočítají.
    let usage: Vec<_> = host.status().borrow().devices.values().map(|d| d.usage).collect();
    assert_eq!(usage, [Usage::default()]);
    host.shutdown().await.unwrap();
    reach(client.status(), "odpojení", |s| s.offer == Offer::Unknown).await;
}

#[tokio::test]
async fn client_sees_its_own_limits() {
    let setup = Setup::new().await;
    let host = setup.host().await;
    let policy = Policy { tokens_per_day: Some(1000), ..Policy::new(Models::auto()) };
    setup.pair(&setup.invite("petr", policy)).await.unwrap();
    let client = setup.connect("Hostitel").await;
    let addr = client.local_addr();
    assert_eq!(chat(addr, "maly").await.status, 404);
    assert_eq!(chat(addr, "auto").await.status, 200);

    let today = Usage { requests: 1, input_tokens: 10, output_tokens: 5 };
    let expected = Allowance {
        tokens_per_day: Some(1000),
        max_concurrent: Some(2),
        today,
        ..Allowance::default()
    };
    reach(client.status(), "limity", |s| s.allowance == Some(expected)).await;
    // Jiný program se totéž dozví přes místní adresu.
    let (offer, allowance) = local_offer(addr).await.unwrap();
    assert!(matches!(offer, Offer::Model(model) if model.id == "auto"));
    assert_eq!(allowance, Some(expected));

    host.shutdown().await.unwrap();
    client.shutdown().await;
    reach_closed(addr).await;
}

/// Port se po ukončení klienta uvolní až s jeho úlohami.
async fn reach_closed(addr: std::net::SocketAddr) {
    for _ in 0..20 {
        if local_offer(addr).await.is_none() {
            return;
        }
    }
    panic!("na {addr} pořád někdo poslouchá");
}

#[tokio::test]
async fn chosen_model_changes_without_a_restart() {
    let setup = Setup::new().await;
    *setup.engine.models.lock().unwrap() = vec![("maly", ""), ("velky", "")];
    let _host = setup.host().await;
    setup.pair(&setup.invite("petr", Policy::new(Models::auto()))).await.unwrap();
    let client = setup.connect("Hostitel").await;
    let refused = chat(client.local_addr(), "auto").await;
    assert!(
        refused.status == 503 && refused.text.contains("not chosen a model"),
        "{}",
        refused.text
    );
    assert_eq!(setup.engine.count(), 0);

    for model in ["velky", "maly"] {
        setup.store.update(|settings| Ok(settings.model.replace(model.to_owned()))).unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(chat(client.local_addr(), "auto").await.status, 200);
        let asked = setup.engine.seen.lock().unwrap().last().unwrap().1.clone();
        assert!(asked.contains(&format!(r#""model":"{model}""#)), "{asked}");
    }
}

#[tokio::test]
async fn provider_switches_the_model_for_everyone() {
    let setup = Setup::new().await;
    let status = |list: &[(&'static str, &'static str)]| {
        *setup.engine.models.lock().unwrap() = list.to_vec();
    };
    status(&[("maly", "loaded"), ("velky", "unloaded"), ("chyba", "unloaded")]);
    let _host = setup.host().await;
    let mut clients = Vec::new();
    for name in ["petr", "jana"] {
        setup.pair(&setup.invite(name, Policy::new(Models::auto()))).await.unwrap();
    }
    clients.push(setup.connect("Hostitel").await);
    let addr = clients[0].local_addr();
    let devices = || setup.store.load().unwrap().unwrap().devices;
    let before = devices();
    let asked = || setup.engine.seen.lock().unwrap().last().unwrap().clone();
    assert_eq!(chat(addr, "auto").await.status, 200);
    assert!(asked().1.contains(r#""model":"maly""#));

    // Požadavek zařízení uprostřed výměny počká a dostane už nový model.
    let switch = setup.store.switch_model("velky");
    let ask = async {
        tokio::time::sleep(Duration::from_millis(1800)).await;
        let settings = setup.store.load().unwrap().unwrap();
        assert_eq!(settings.switching_to(), Some("velky"));
        chat(addr, "auto").await
    };
    let (switched, answer) = tokio::join!(switch, ask);
    switched.unwrap();
    assert_eq!(answer.status, 200, "{}", answer.text);
    assert!(asked().1.contains(r#""model":"velky""#), "{:?}", asked());
    let settings = setup.store.load().unwrap().unwrap();
    assert_eq!((settings.switching_to(), settings.model.as_deref()), (None, Some("velky")));
    assert_eq!(devices(), before);

    // Co se nepovede, nechá nabídku, jak byla.
    let count = setup.engine.count();
    let missing = setup.store.switch_model("neni").await.unwrap_err();
    assert!(matches!(missing, Error::UnknownName(_)), "{missing}");
    assert_eq!(setup.engine.count(), count);
    let failed = setup.store.switch_model("chyba").await.unwrap_err();
    assert!(failed.to_string().contains("malo pameti"), "{failed}");
    let settings = setup.store.load().unwrap().unwrap();
    assert_eq!((settings.switching_to(), settings.model.as_deref()), (None, Some("velky")));

    status(&[("maly", "omlx-loaded"), ("velky", "omlx")]);
    setup.store.switch_model("velky").await.unwrap();
    assert!(asked().0.starts_with("POST /v1/models/velky/load "), "{:?}", asked());

    // Engine, který to neumí, například Ollama.
    status(&[("maly", ""), ("velky", "")]);
    let refused = setup.store.switch_model("maly").await.unwrap_err();
    assert!(matches!(refused, Error::CannotLoad), "{refused}");
}

#[tokio::test]
async fn sharing_can_be_paused_for_everyone() {
    let setup = Setup::new().await;
    let host = setup.host().await;
    let invite = setup.invite("petr", Policy::new(Models::auto()));
    setup.pair(&invite).await.unwrap();
    let client = setup.connect("Hostitel").await;
    let addr = client.local_addr();
    assert_eq!(chat(addr, "auto").await.status, 200);

    setup
        .store
        .update(|settings| {
            settings.pause(None);
            Ok(())
        })
        .unwrap();
    reach(host.status(), "pozastavení", |s| s.paused.is_some()).await;
    let before = setup.engine.count();
    let refused = chat(addr, "auto").await;
    assert_eq!(refused.status, 503);
    assert!(refused.text.contains("sharing_paused"), "{}", refused.text);
    assert_eq!(setup.engine.count(), before);
    let told = |s: &ClientStatus| matches!(&s.offer, Offer::Refused(why) if why.contains("paused sharing"));
    reach(client.status(), "důvod u klienta", told).await;

    setup
        .store
        .update(|settings| {
            settings.resume();
            Ok(())
        })
        .unwrap();
    reach(host.status(), "obnovení", |s| s.paused.is_none()).await;
    assert_eq!(chat(addr, "auto").await.status, 200);
}

#[tokio::test]
async fn running_host_reports_its_state_to_other_programs() {
    let setup = Setup::new().await;
    assert_eq!(setup.store.live().unwrap(), None);
    let host = setup.host().await;
    let wait = async |what, condition: &dyn Fn(&Live) -> bool| {
        let search = async {
            loop {
                // Jiný program čte stejnou složku, nic jiného o hostiteli neví.
                let other = HostStore::new(setup.store.dir());
                if other.live().unwrap().is_some_and(|live| condition(&live)) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let found = tokio::time::timeout(Duration::from_secs(20), search).await;
        found.unwrap_or_else(|_| panic!("nenastalo: {what}"));
    };
    wait("relay", &|live| live.relay == RelayState::Connected).await;

    let name = setup.pair(&setup.invite("petr", everything())).await.unwrap();
    let client = setup.connect(&name).await;
    wait("připojené zařízení", &|live| live.connected.len() == 1).await;
    client.shutdown().await;
    wait("odpojené zařízení", &|live| live.connected.is_empty()).await;

    host.shutdown().await.unwrap();
    assert_eq!(setup.store.live().unwrap(), None);
    // Nové spuštění nesmí hlásit stav z minula.
    let host = setup.host().await;
    assert!(setup.store.live().unwrap().unwrap().connected.is_empty());
    host.shutdown().await.unwrap();
}

#[tokio::test]
async fn backup_contains_only_whom_the_user_allowed() {
    let setup = Setup::new().await;
    let _host = setup.host().await;
    let listen = |port: u16| Some(std::net::SocketAddr::from(([127, 0, 0, 1], port)));
    for (number, name) in ["a", "b", "c"].into_iter().enumerate() {
        let invite = setup.invite(name, Policy::new(Models::auto()));
        let port = listen(20_000 + number as u16);
        let options = setup.relay.options();
        setup.clients.pair(&invite, Some(name.into()), port, &options).await.unwrap();
    }
    let order = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    assert_eq!(setup.clients.backup().unwrap(), None);
    for wrong in [&["a"][..], &["a", "a"]] {
        assert!(matches!(setup.clients.set_backup(order(wrong)), Err(Error::BackupOrder)));
    }
    let unknown = setup.clients.set_backup(order(&["a", "x"]));
    assert!(matches!(unknown, Err(Error::UnknownName(name)) if name == "x"));

    let first = setup.clients.set_backup(order(&["c", "a"])).unwrap().unwrap();
    assert_eq!(first.order, ["c", "a"]);
    // Agenti mají adresu uloženou, proto změna pořadí adresu nechá.
    let changed = setup.clients.set_backup(order(&["a", "b", "c"])).unwrap().unwrap();
    assert_eq!(changed.listen, first.listen);

    setup.clients.remove("a").unwrap();
    assert_eq!(setup.clients.backup().unwrap().unwrap().order, ["b", "c"]);
    setup.clients.remove("b").unwrap();
    assert_eq!(setup.clients.backup().unwrap(), None);
}

/// Nastavení se dvěma relayi, na kterých platí stejný token.
struct Moving {
    setup: Setup,
    second: TestRelay,
    options: NetworkOptions,
}

impl Moving {
    async fn new() -> Self {
        let (setup, second) = (Setup::new().await, TestRelay::start().await);
        let mut options = setup.relay.options();
        options.relay_roots.extend(second.options().relay_roots);
        Self { setup, second, options }
    }

    fn new_relay(&self) -> Relay {
        let mut relay = Relay::new(self.second.network.relay.url.as_str()).unwrap();
        relay.token = Some(TOKEN.into());
        relay
    }

    async fn host(&self) -> StoredHost {
        self.setup.store.start(self.options.clone()).await.unwrap()
    }

    fn change_relay(&self, relay: Relay) {
        self.setup
            .store
            .update(|settings| {
                settings.change_relay(relay);
                Ok(())
            })
            .unwrap();
    }

    async fn pair(&self, invite: &Invite, name: &str) {
        let clients = &self.setup.clients;
        clients.pair(invite, Some(name.into()), Some(LOCAL), &self.options).await.unwrap();
    }

    async fn connect(&self, name: &str) -> Client {
        let saved = &self.setup.clients.hosts().unwrap()[name];
        let config = self.setup.clients.config(saved, &self.options).unwrap();
        let client = Client::start(config).await.unwrap();
        reach(client.status(), "připojení", |s| matches!(s.host, HostLink::Connected(_))).await;
        client
    }

    async fn wait(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        let search = async {
            while !condition(self) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let found = tokio::time::timeout(Duration::from_secs(25), search).await;
        found.unwrap_or_else(|_| panic!("nenastalo: {what}"));
    }

    fn saved(&self, name: &str) -> Relay {
        self.setup.clients.hosts().unwrap()[name].relay.clone()
    }

    fn waiting(&self) -> usize {
        self.setup.store.load().unwrap().unwrap().old_relays.len()
    }
}

#[tokio::test]
async fn devices_follow_a_changed_relay_without_new_links() {
    let moving = Moving::new().await;
    let invite = |name| moving.setup.invite(name, everything());
    let host = moving.host().await;
    moving.pair(&invite("online"), "online").await;
    moving.pair(&invite("offline"), "offline").await;
    let link = invite("later");
    let online = moving.connect("online").await;
    // Otisk klíče k jinému uložení téhož hostitele se nesmí splést.
    let old = moving.saved("online");

    moving.change_relay(moving.new_relay());
    host.shutdown().await.unwrap();
    let host = moving.host().await;
    reach(online.status(), "odpojení", |s| !matches!(s.host, HostLink::Connected(_))).await;
    reach(online.status(), "návrat", |s| matches!(s.host, HostLink::Connected(_))).await;
    // Odpověď, která běží během přechodu, se nepřeruší.
    let mut answer = open(online.local_addr(), "nekonecny").await;
    moving.wait("nový relay u připojeného", |m| m.saved("online") == m.new_relay()).await;
    let received = async {
        for _ in 0..300 {
            tokio::io::AsyncReadExt::read_exact(&mut answer, &mut [0; 48]).await.unwrap();
        }
    };
    tokio::time::timeout(Duration::from_secs(20), received).await.expect("odpověď se zastavila");
    drop(answer);
    assert!(moving.saved("offline") == old && moving.waiting() == 1);
    assert_eq!(chat(online.local_addr(), "maly").await.status, 200);

    // Ani token se nedá přečíst přes místní adresu, kterou vidí každý program na počítači.
    for path in ["/dropcord/limits", "/dropcord/usage", "/dropcord/relay", "/v1/models"] {
        assert!(!get(online.local_addr(), path).await.text.contains(TOKEN), "{path}");
    }

    // Zařízení, které bylo při změně vypnuté, i odkaz vydaný před ní vedou na starý relay.
    let offline = moving.connect("offline").await;
    moving.pair(&link, "later").await;
    let later = moving.connect("later").await;
    for name in ["offline", "later"] {
        moving.wait(name, |m| m.saved(name) == m.new_relay()).await;
    }
    moving.wait("starý relay už není potřeba", |m| m.waiting() == 0).await;

    // Bez prvního relaye vše funguje dál i po novém spuštění.
    for client in [online, offline, later] {
        client.shutdown().await;
    }
    host.shutdown().await.unwrap();
    let Moving { setup, second, options } = moving;
    let Setup { relay, engine, store, clients, _dir } = setup;
    drop(relay);
    let setup = Setup { relay: TestRelay::start().await, engine, store, clients, _dir };
    let moving = Moving { setup, second, options };
    let _host = moving.host().await;
    for name in ["online", "offline", "later"] {
        assert_eq!(chat(moving.connect(name).await.local_addr(), "maly").await.status, 200);
    }
}

#[tokio::test]
async fn unreachable_new_relay_cuts_nobody_off() {
    let moving = Moving::new().await;
    let host = moving.host().await;
    moving.pair(&moving.setup.invite("petr", everything()), "petr").await;
    let old = moving.saved("petr");
    host.shutdown().await.unwrap();

    // Na adrese nikdo neposlouchá, například kvůli překlepu.
    moving.change_relay(Relay::new("https://127.0.0.1:9").unwrap());
    let host = moving.host().await;
    let client = moving.connect("petr").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(chat(client.local_addr(), "maly").await.status, 200);
    assert!(moving.saved("petr") == old && moving.waiting() == 1);
    host.shutdown().await.unwrap();

    // Oprava adresy zařízení převede rovnou na správnou.
    moving.change_relay(moving.new_relay());
    let _host = moving.host().await;
    moving.wait("nový relay", |m| m.saved("petr") == m.new_relay() && m.waiting() == 0).await;
    assert_eq!(chat(client.local_addr(), "maly").await.status, 200);
}

#[tokio::test]
async fn devices_learn_a_new_token() {
    let moving = Moving::new().await;
    let host = moving.host().await;
    moving.pair(&moving.setup.invite("petr", everything()), "petr").await;
    let client = moving.connect("petr").await;
    let change = |settings: &mut HostSettings| {
        let mut relay = settings.relay.clone();
        relay.token = Some(NEW_TOKEN.into());
        settings.change_relay(relay);
        Ok(())
    };
    moving.setup.store.update(change).unwrap();
    assert_eq!(moving.waiting(), 0);
    host.shutdown().await.unwrap();
    let host = moving.host().await;
    let new = |m: &Moving| m.saved("petr").token.as_deref() == Some(NEW_TOKEN);
    moving.wait("nový token", new).await;
    assert_eq!(chat(client.local_addr(), "maly").await.status, 200);
    // Další navázání už s novým tokenem.
    host.shutdown().await.unwrap();
    let _host = moving.host().await;
    let connected = |s: &ClientStatus| matches!(s.host, HostLink::Connected(_));
    reach(client.status(), "odpojení", |s| !connected(s)).await;
    reach(client.status(), "návrat", connected).await;
    assert_eq!(chat(client.local_addr(), "maly").await.status, 200);
}

#[tokio::test]
async fn access_ends_by_itself_and_can_be_extended() {
    let setup = Setup::new().await;
    let _host = setup.host().await;
    let now = || {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        now.unwrap().as_secs()
    };
    let end = |ends| Policy { ends, ..everything() };
    let far = now() + 3600;
    setup.pair(&setup.invite("petr", end(Some(far)))).await.unwrap();
    let client = setup.connect("Hostitel").await;
    let addr = client.local_addr();
    assert_eq!(chat(addr, "maly").await.status, 200);
    let ends = |s: &ClientStatus| s.allowance.and_then(|allowance| allowance.ends);
    reach(client.status(), "konec u klienta", |s| ends(s) == Some(far)).await;

    let set = |ends| {
        let change = |settings: &mut HostSettings| {
            settings.device_mut("petr")?.policy.ends = ends;
            Ok(())
        };
        setup.store.update(change).unwrap();
    };
    set(Some(now() + 3));
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let mut running = open(addr, "nekonecny").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    // Skončí bez zásahu, na otevřeném spojení. Rozepsaná odpověď pokračuje.
    let refused = chat(addr, "maly").await;
    assert_eq!(refused.status, 403);
    assert!(refused.text.contains("access_ended"), "{}", refused.text);
    let mut rest = vec![0; 20_000];
    let rest = tokio::io::AsyncReadExt::read_exact(&mut running, &mut rest);
    tokio::time::timeout(Duration::from_secs(20), rest).await.unwrap().unwrap();
    drop(running);
    let told = |s: &ClientStatus| matches!(&s.offer, Offer::Refused(why) if why.contains("access has ended"));
    reach(client.status(), "důvod u klienta", told).await;
    assert!(matches!(client.status().borrow().host, HostLink::Connected(_)));

    // Prodloužení nepotřebuje nový odkaz.
    set(None);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(chat(addr, "maly").await.status, 200);
}

#[tokio::test]
async fn others_wait_while_the_owner_uses_the_model() {
    let setup = Setup::new().await;
    let change = |owner_first| {
        setup.store.update(|settings| {
            settings.owner_first = owner_first;
            Ok(())
        })
    };
    let own = |running| *setup.engine.own.lock().unwrap() = running;
    change(true).unwrap();
    let _host = setup.host().await;
    let mut policy = everything();
    policy.max_concurrent = 4;
    let invite = setup.invite("petr", policy);
    setup.pair(&invite).await.unwrap();
    let client = setup.connect("Hostitel").await;
    let addr = client.local_addr();
    let ask = || tokio::spawn(async move { chat(addr, "maly").await.status });
    let waits = async |asked: &mut tokio::task::JoinHandle<u16>| {
        tokio::time::timeout(Duration::from_millis(1500), asked).await.is_err()
    };

    // Engine, který nehlásí, co dělá, nikoho nezdrží.
    assert_eq!(ask().await.unwrap(), 200);
    // Požadavky zařízení se za vlastní práci poskytovatele nepovažují.
    own(Some(0));
    let running = open(addr, "nekonecny").await;
    assert!(!waits(&mut ask()).await);
    drop(running);

    own(Some(1));
    let before = setup.engine.count();
    let mut waiting = ask();
    assert!(waits(&mut waiting).await);
    assert_eq!(setup.engine.count(), before);
    // Krátká přestávka mezi dvěma požadavky poskytovatele ještě nikoho nepustí.
    own(Some(0));
    assert!(waits(&mut waiting).await);
    let done = tokio::time::timeout(Duration::from_secs(6), waiting).await;
    assert_eq!(done.expect("fronta se nepohnula").unwrap(), 200);

    // Vypnutí platí hned i pro toho, kdo už čeká.
    own(Some(1));
    let mut waiting = ask();
    assert!(waits(&mut waiting).await);
    change(false).unwrap();
    let done = tokio::time::timeout(Duration::from_secs(4), waiting).await;
    assert_eq!(done.expect("vypnutí se neprojevilo").unwrap(), 200);
}
