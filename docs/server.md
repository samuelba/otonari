# Otonari on a server

The server runs the same engine as the desktop app, behind a password, with a web app for phones,
tablets and other computers. It controls Sonos rooms and Spotify Connect devices. It does not play
music itself, and the web app does not play it in the browser.

A device called “Web Player” is a tab with open.spotify.com, on any computer with that account.
Browsers may not let a tab in the background start music. Otonari then asks to press play there once.

Run it at home: it has to reach the speakers, and they have to reach it.

## With Docker Compose

```sh
cp .env.example .env   # and fill it in
docker compose up -d
```

- `OTONARI_SONOS_HOST` is the address of any one speaker. The Sonos app shows it under About My
  System. Containers cannot search the network for speakers, so give that speaker a fixed address.
- `OTONARI_HOST_IP` is the address of the computer that runs Docker. The speakers report every
  change to its port 4701, so its firewall has to let them in. When they cannot reach it, Otonari
  asks them every few seconds instead.
- `OTONARI_PUBLIC_URL` has to be exactly what is in the address bar. Otonari refuses every other
  name.

The web app itself is on `127.0.0.1:4700`, for a proxy on the same computer that adds HTTPS.
Spotify logins need HTTPS.

### Behind Traefik

```sh
docker compose -f docker-compose.yml -f docker-compose.traefik.yml up -d
```

Otonari believes what comes from the `TRAEFIK_NETWORK` about who is asking. If you do not trust
every container in it, make a network with only Traefik and Otonari.

### Behind another proxy

Pass on the `Host` header and WebSockets, and set `X-Forwarded-For`. Then set
`OTONARI_TRUST_PROXY=true`, or everybody shares the limit for wrong passwords. Only do that when
nobody can get around the proxy: whoever can, may pretend to have any address.

## The first start

1. Open the address and enter the password.
2. Follow the steps to create a Spotify app. The redirect URI to enter is
   `https://otonari.example.com/auth/spotify/callback`, with your own address.
3. Add everybody who listens, and let each of them log in to Spotify once.
4. Say whose Spotify account in Sonos is whose.

On a phone, “Add to home screen” in the browser's menu installs it like an app.

## The password

There is one password for the household. Whoever has it can play music everywhere and change every
setting. Five wrong tries from one address lock that address out for five minutes. A login lasts
until it has not been used for 30 days, and changing the password ends all of them. An
[AI agent](agent.md) does not need the password. It has a key of its own, which a new password ends
too.

To keep the password itself out of `.env`, use its Argon2id hash, with every `$` written as `$$`:

```sh
echo -n 'your password' | argon2 "$(openssl rand -hex 16)" -id -k 19456 -t 2 -p 1 -e
```

`OTONARI_PASSWORD_FILE` reads either of them from a file instead, such as a Docker secret.

## All settings

| Variable | Default | |
|---|---|---|
| `OTONARI_PUBLIC_URL` | `http://127.0.0.1:4700` | The address people open |
| `OTONARI_PASSWORD` | | The password or its Argon2id hash |
| `OTONARI_PASSWORD_FILE` | | A file with one of them, instead |
| `OTONARI_LISTEN` | `127.0.0.1:4700` | Where the web app is served |
| `OTONARI_DATA` | `data` | Settings, logins and earlier searches. Keep it private: it holds the Spotify logins. Its folder `cache` has up to about 200 MB of covers and lists, which backups can leave out |
| `OTONARI_WEB` | `web` | The files of the web app |
| `OTONARI_TRUST_PROXY` | `false` | Believe `X-Forwarded-For` |
| `OTONARI_SONOS_HOST` | found by itself | One or more speakers, with commas between them |
| `OTONARI_EVENT_PORT` | any free port | Where speakers report changes |
| `OTONARI_EVENT_ADDRESS` | found by itself | That port as the speakers see it, such as `192.0.2.10:4701` |

## Working on the web app

It is in `crates/otonari-web`, made with [Leptos](https://leptos.dev) and
[Trunk](https://trunkrs.dev).

```sh
rustup target add wasm32-unknown-unknown
(cd crates/otonari-web && trunk build --release)      # into target/web
OTONARI_PASSWORD='something long' OTONARI_WEB=target/web cargo run -p otonari-server
```

The tests in `crates/otonari-web/e2e` open it in a browser, with a household that does not exist:

```sh
cargo build -p otonari-server
cd crates/otonari-web/e2e && npm ci && npx playwright install chromium && npm test
```
