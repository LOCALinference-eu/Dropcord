// Texty nápovědy u ikonek s otazníkem. Každý bod má nadpis a jednu až dvě věty: proč to je,
// jak to funguje a co se kdy stane. Tvrzení musí odpovídat chování jádra.

/// Denní spotřeba se nuluje o půlnoci UTC, uživatel ale vidí svůj čas.
const reset = () => {
  const midnight = new Date();
  midnight.setUTCHours(24, 0, 0, 0);
  return new Intl.DateTimeFormat("en", {
    hour: "numeric", minute: "2-digit",
    hourCycle: new Intl.DateTimeFormat(undefined, { hour: "numeric" }).resolvedOptions().hourCycle,
  }).format(midnight);
};

const INPUT_OUTPUT = "Input tokens are what was sent to the model, output tokens are what it wrote. Coding agents send the whole conversation again with every step, so input is usually much larger. Text the engine still remembers from the last step counts too, although it costs almost no work.";

export const HELP = {
  about: ["What is Dropcord?", [
    ["The name", "A drop cord is an extension cord. You run it to a friend, and they use your power. Here it is your AI model."],
    ["What it does", "It lets one computer use an AI model that runs on another one, for example your laptop using your desktop at home."],
    ["Who can read it", "Everything is encrypted between the two computers. Only the computer that runs the model can read the requests."],
    ["Can I do both?", "Yes. The same app can share your model and use someone else's."],
  ]],

  // Hlavní stránka
  sharing: ["Sharing", [
    ["How it works", "Devices you invited send requests to the model on this computer, and it sends the answers back."],
    ["When you pause", "Answers in progress finish. New requests get a message to try again later. Nobody loses access."],
    ["When you close this window", "Sharing keeps running. To stop it completely, choose Quit and disconnect in Settings or in the menu of the icon near the clock."],
    ["When this computer sleeps or is off", "Others cannot use the model until it is back on."],
  ]],
  model: ["Model you are sharing", [
    ["How it works", "One model is shared, the one your engine has loaded right now. Nobody you invited can load or switch models, only you can."],
    ["Changing the model", "Click Change model, or switch it in your engine. Everyone gets the new one automatically and nothing needs to be set up again."],
    ["When it changes back", "Another program on this computer asked the engine for the old model, often a coding agent that has it set as its default. Dropcord then shares what is loaded."],
    ["When no model is loaded", "Requests get an error until you load one."],
    ["Context", "How much text the model can work with at once, in tokens. 100K tokens is roughly a 300-page book."],
  ]],
  devices: ["Who can use it", [
    ["How it works", "Only devices you invite can connect. Each one has its own link and its own limits."],
    ["What they can do", "Only send requests to the shared model. They cannot open your files or control your engine."],
    ["What you see", "Who is connected and how many tokens they used today. Dropcord does not save what they write, but your engine may keep its own log."],
    ["Milliseconds", "How long the way to the device and back takes, so how much the connection adds to every answer. Directly is usually faster than through the relay."],
    ["Tokens", "Models count text in tokens, small pieces of about 4 characters. Both requests and answers count."],
  ]],
  clients: ["Models shared with you", [
    ["How it works", "Your apps talk to an address on this computer. Dropcord sends the requests, encrypted, to the computer with the model."],
    ["Context", "How much text the model can work with at once, in tokens. 100K tokens is roughly a 300-page book."],
    ["When it is not available", "Their computer is off or they paused sharing. It comes back by itself. With two or more providers you can turn on automatic switching."],
    ["Keep Dropcord running", "Your apps need it. You can close this window, but do not choose Quit and disconnect."],
    ["Milliseconds", "The way to their computer and back. If it is low, slow answers mean a busy model."],
  ]],
  rename: ["Renaming", [
    ["Where the name shows", "In this window and in your apps, usually in brackets after the model, for example flash-next (Tom)."],
    ["When you can change it", "At any time. The connection stays, and so does the model you chose in your app. The new name shows there within about 10 seconds, in Claude Code the next time you start it. Codex cannot show it."],
    ["Who sees it", "Only you. The person who shares the model does not learn it."],
  ]],
  backup: ["Automatic switching", [
    ["How it works", "Apps use one address for several providers. The first one in your order that can answer gets the request, for example when the others are off, paused or over a limit."],
    ["Who can read it", "Whoever answers. That is why nobody is added until you choose them."],
    ["What changes for your apps", "Another model may answer, and the shortest context of all applies."],
    ["When the first one is back", "Your work returns to it after 5 minutes without requests, so that the model does not read the whole conversation again too often."],
  ]],

  // Nastavení sdílení
  engine: ["Your model", [
    ["What an engine is", "The program that runs the model on this computer, for example Basalt, Gufo or oMLX. Dropcord does not run models itself."],
    ["How it is found", "Dropcord looks for engines with a model on this computer. If there are several, you choose one, and the one with a loaded model is offered first. If yours is not found, load a model in it or enter the address shown in the engine."],
    ["What happens", "The model it has loaded is shared and nothing in the engine changes. If it offers more models, you can choose another one, and the engine loads it when you start sharing. One computer shares one model at a time."],
  ]],
  engine_key: ["Engine API key", [
    ["When you need it", "Only if you set a key in your engine. Otherwise leave it empty."],
    ["Who sees it", "It stays on this computer. Devices you invite never get it."],
  ]],
  relay: ["Relay server", [
    ["Why it is needed", "Home computers usually cannot be reached from the internet. The relay is a small server that helps your devices find each other."],
    ["How it works", "Devices then connect directly if they can. If not, the relay passes the encrypted data along. It sees who connects, when and how much, but not the content."],
    ["Which one to choose", "The one closest to where the model is used. The list starts with the server closest to this computer, which is right if people near you use the model. If they are in another part of the world, choose by the flag. Servers from the list are free, need no sign-up and are looked after by the authors of Dropcord. After a lot of data in one day they only slow down, and you see it here. Your company or a friend may run their own, or you can run the free iroh-relay program yourself."],
    ["Load and distance", "The bar shows how much of its own capacity the server uses right now, so you can compare servers of any size. The milliseconds are the way from this computer to the server and back. It matters only for devices that cannot connect directly."],
    ["When you change it", "Devices you already invited learn the new server by themselves the next time they connect. Until then the old one has to keep running."],
  ]],
  moving: ["Moving to another relay", [
    ["What happens", "This computer can be reached through both servers. Each device gets the new address when it connects, checks that it works and switches. An answer in progress is not interrupted."],
    ["How long it takes", "Until the last device connects, 90 days at most. After that the ones that did not make it need a new link."],
    ["Unused links", "They work too. Whoever uses one moves to the new server right away."],
    ["Older versions of Dropcord", "They do not know how to move. The app on that device needs an update first."],
  ]],
  slowed: ["When a relay slows down", [
    ["Why", "Free servers are shared, so after a lot of data in 24 hours they slow one address down, and at the end of a monthly allowance everybody. They never cut anyone off."],
    ["Whose connection it is", "Both sides see it, because a slow connection on one side makes the answers slow on the other."],
    ["What helps", "It passes by itself. Devices connected directly are not affected, only those that go through the relay. If it happens often, run your own relay. A small server is enough."],
  ]],
  token: ["Access token", [
    ["Why it is needed", "It is the password of a private relay, so that strangers cannot use it. You get it from whoever runs the relay. Servers from the list do not need one."],
    ["Who sees it", "Your invite links contain it, so people you invite do not have to enter anything. Send the links privately."],
    ["When you change it", "Devices you already invited learn the new token by themselves when they connect. The relay has to accept the old one until then."],
  ]],
  name: ["Name of this computer", [
    ["What it is for", "People see it when they open your invite link, so they know whose model it is. Choose something they will recognize."],
    ["When you change it", "Only new invite links use the new name. Devices you already invited keep the old one."],
  ]],
  parallel: ["Requests at once", [
    ["How it works", "This many requests from all devices together run in your engine at the same time. The others wait in a queue for up to 5 minutes."],
    ["What to choose", "More at once means each answer is slower. If your engine has its own setting for this, use the same number."],
  ]],
  relay_name: ["Display name", [
    ["What it is for", "People you invite see it next to the relay address, for example your company name. It changes nothing else."],
  ]],
  relay_only: ["Hide my IP address", [
    ["Why", "Two devices normally connect directly, because it is faster. Each then sees the IP address of the other."],
    ["What happens", "With this on, everything goes through the relay. Others do not see your address, the relay still does. Answers may be slower."],
  ]],
  autostart: ["Start when I sign in", [
    ["What happens", "After you restart the computer and sign in, Dropcord starts by itself without opening a window. Sharing and your connections continue."],
    ["Who turns it on", "Dropcord does it once, when you first share or add a model, so that a restart does not cut anybody off. If you turn it off, it stays off."],
    ["If it is off", "You need to open Dropcord after each restart. Until then nobody can use your model and you cannot use the models of others."],
  ]],
  battery: ["Share while on battery", [
    ["Why it is off", "Running a model drains the battery quickly."],
    ["What happens", "When you unplug, answers in progress finish and new requests get a message to try again later. Sharing resumes when you plug in."],
  ]],
  owner_first: ["My own use goes first", [
    ["What it is for", "You run the model and want it fast for yourself. While it works for you on this computer, requests from others wait in a queue."],
    ["What others notice", "Their answers start later. After 5 minutes of waiting they are told that the model is busy."],
    ["When you stop", "The others continue about 3 seconds after your last request. Answers that already started are not interrupted."],
    ["Which engines", "The engine must report what it is doing. Basalt does. With an engine that does not, nobody waits."],
  ]],
  updates: ["Check for new versions", [
    ["What happens", "After it starts, once a day and when you open this window, Dropcord asks our website for the number of the newest version. It sends nothing about you, but the website sees your IP address, like with any visit."],
    ["When there is a new one", "You see it at the top of this window. Update now downloads it from GitHub, checks our signature, lets answers in progress finish and starts the new version. Unless you allow automatic updates, nothing is downloaded or installed until you click. If the button is missing, download the new version from our website."],
    ["If it is off", "Dropcord asks only when you choose Check for updates at the bottom of Settings. Do it from time to time, a new version may fix a security problem."],
  ]],
  automatic: ["Automatic updates", [
    ["When it happens", "When nobody has used a model through this computer for 10 minutes, neither you nor the people you share with, and this window is closed. If somebody starts while the new version downloads, Dropcord waits for the next quiet moment."],
    ["What others notice", "The connection is gone for a few seconds, then it comes back by itself. Links, devices and settings stay."],
    ["Not on the first day", "A new version installs two days after its release, so we can take back one with a mistake. A security fix does not wait, and neither does a version that the relay server requires."],
    ["If it fails", "The previous version stays and you see it at the top of this window. Dropcord does not try the same version again by itself, you can with Update now."],
    ["On Linux", "Your system asks for the administrator password, so it cannot happen by itself. You get a notification instead."],
  ]],

  notices: ["Notifications", [
    ["What happens", "The system shows a short message when a new device connects, when a device uses up its tokens for today, when sharing pauses on battery, when a relay server slows you or the other side down, and when a new version waits for you. Click it to open this window."],
    ["How often", "Once a day about the same thing at most, and not while you are looking at this window. When a relay server is slow, the icon near the clock has an orange dot for as long as it lasts."],
    ["If it is off", "You still see everything in this window."],
  ]],
  schedule: ["Share only at certain times", [
    ["What happens", "At the start sharing turns on by itself. At the end, answers in progress finish and new requests get a message to try again later."],
    ["Over midnight", "From 18:00 to 8:00 on Friday means until Saturday morning. The same start and end means 24 hours."],
    ["If you want to share right now", "Turn this off. Resuming a pause does not change the schedule."],
  ]],

  // Pozvání a limity
  invite: ["Inviting a device", [
    ["How it works", "You get a link that connects one device. For a second computer, create another link."],
    ["How long the link works", "You choose, up to 30 days. It stops working as soon as someone uses it, and you can cancel it before that. Choose a short time if other people could read the message with the link."],
    ["What they get", "The device can use your model until you remove it, or until the day you choose. It cannot do anything else on your computer."],
    ["What they need", "Dropcord on their computer. They do not need an account or any settings."],
  ]],
  limits: ["Limits", [
    ["Why", "So that one device cannot take the whole computer. For your own devices you usually do not need any."],
    ["When a limit is reached", "The device gets an error that says which limit it was. Nothing changes for the others."],
    ["When you change them", "New limits apply right away. The device does not need a new link."],
  ]],
  ends: ["When the access ends", [
    ["What happens", "The device can use the model until the end of the day you choose. Then new requests get a message that the access has ended. An answer in progress finishes."],
    ["If you want to extend it", "Choose a later day, or none. It works again right away and the device does not need a new link."],
    ["How long the link works is something else", "That is the time in which the link has to be used for the first time."],
  ]],
  tokens_per_day: ["Tokens per day", [
    ["What counts", "Both requests and answers. A token is about 4 characters of text."],
    ["How much to allow", "Coding agents send the whole conversation again with each step, so they easily use millions a day."],
    ["When it is used up", () => `The answer in progress finishes, then the device waits until ${reset()}, when the count starts again.`],
  ]],
  requests_per_minute: ["Requests per minute", [
    ["What it is for", "It slows down a program that sends too many requests in a row. A coding agent sends one with each step."],
    ["When it is reached", "The device gets an error that says how long to wait."],
  ]],
  max_output_tokens: ["Tokens per answer", [
    ["What it is for", "It stops very long answers, which would keep others waiting."],
    ["When it is reached", "The answer ends there, even in the middle of a sentence. If the model thinks before it answers, that usually counts too."],
  ]],
  max_concurrent: ["Requests at once", [
    ["How it works", "This many requests from this device can run or wait in the queue at the same time. Any more get an error to try again."],
    ["What to choose", "2 is enough for one coding agent and leaves room for others. Allow more for someone who runs several agents at once."],
  ]],

  // Spotřeba
  usage_shared: ["Used by your devices", [
    ["What it shows", "How many tokens each device you invited used, for each model you shared."],
    ["Input and output", INPUT_OUTPUT],
    ["Who sees it", "You see all your devices. Each device sees only its own numbers. The relay and the authors of Dropcord see none of it."],
    ["When a day starts", `A new day starts at ${reset()} your time.`],
  ]],
  usage_used: ["Used from others", [
    ["What it shows", "How many tokens this computer used from people who share their model with you."],
    ["Input and output", INPUT_OUTPUT],
    ["Where it comes from", "The computer that runs the model counts the tokens and tells you your part. The numbers update a few seconds after each answer."],
    ["When they are offline", "You still see the last numbers you received."],
  ]],

  // Připojení k cizímu modelu
  link: ["Invite link", [
    ["Where to get it", "The person who shares the model creates it in their Dropcord and sends it to you. It starts with dropcord://pair."],
    ["If it does not work", "Each link works once and only for a limited time. Ask for a new one."],
    ["What happens next", "You will see whose model it is and confirm. Nothing connects before that."],
  ]],
  trust: ["Who can read what", [
    ["The person who runs the model", "Can read everything you send, including files your apps attach. Their computer needs it to answer."],
    ["The relay", "Cannot read anything. It sees who connects, when and how much."],
    ["Your computer", "Dropcord gives them no access to it. A coding agent is different: it opens files and runs commands the model asks for, and they control the model. Let the agent ask you before it runs anything."],
  ]],
  opencode: ["OpenCode / OpenChamber", [
    ["What it is", "An app that writes and edits code with an AI model. It is also a simple way to just chat with the model. OpenChamber is built on it and uses the same settings, so connecting once is enough for both."],
    ["What Connect does", "It adds one small file to OpenCode with the shared model. Your own settings and other models stay as they are, also those from other people. You need OpenCode 2, older versions do not work."],
    ["How the model looks there", "Its real name, with the person who shares it in brackets, for example flash-next (Tom). To change the name in brackets, choose Rename in the menu at the model."],
    ["If it says OFFLINE", "The model cannot be used right now, for example because the computer of that person is off. The word disappears by itself, usually within 10 seconds after the model is back."],
    ["When you disconnect", "Only this model is removed. Everything else in OpenCode stays."],
  ]],
  codex: ["Codex", [
    ["What it is", "The coding agent from OpenAI that runs in a terminal."],
    ["What Connect does", "It adds a separate profile to Codex. Only the command shown here uses the shared model. Plain codex works as before, with your own account. Each person has a different command."],
    ["What the other computer needs", "An engine that supports the Responses interface. Basalt does."],
    ["A warning when it starts", "Codex says it has no metadata for the model auto. That is expected, Dropcord gives it the right context length."],
  ]],
  claude: ["Claude Code", [
    ["What it is", "The coding agent from Anthropic that runs in a terminal."],
    ["What Connect does", "It adds a separate settings file. Only the command shown here uses the shared model. Plain claude works as before, with your own account. Each person has a different command."],
    ["Not supported by Anthropic", "They do not support Claude Code with other models. It works in our tests, but an update may break it. The cost it shows is made up, nobody bills it."],
    ["What the other computer needs", "An engine that supports the Messages interface, Basalt does, and a model with a context of at least 64K tokens."],
  ]],
  other_app: ["Any other app", [
    ["Which apps work", "Most apps that let you add your own AI provider. Look for OpenAI-compatible, custom provider or base URL in their settings."],
    ["Base URL", "An address on this computer. It works only here and only while Dropcord is running."],
    ["Why the model is called auto", "It means the model they have loaded right now. When they switch models, you do not need to change anything."],
  ]],
};
