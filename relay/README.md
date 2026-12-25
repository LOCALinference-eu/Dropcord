# Your own relay

A relay helps devices find each other and passes encrypted data along when they cannot connect directly. It cannot read the content.

You need a server with a public IP address and Docker, a domain name that points to it, and open ports 80/TCP, 443/TCP and 7842/UDP.

1. Copy `config.toml`, `docker-compose.yml` and `.env.example` to a folder on the server.
2. In `config.toml`, change `hostname` and `contact`.
3. Create the token:

   ```bash
   echo "IROH_RELAY_ACCESS_TOKEN=$(openssl rand -hex 32)" > .env
   chmod 600 .env
   ```

4. Start it with `docker compose up -d`.
5. In Dropcord, open Settings, set Server to **My own relay** and enter the address and the token.
6. Enter a wrong token on purpose. Dropcord must say that the relay rejected it. If it connects anyway, the relay is open to everyone.

The [full guide](https://dropcord.localinference.eu/self-hosted-relay/) explains each step. The program is [iroh-relay](https://github.com/n0-computer/iroh), used unchanged.
