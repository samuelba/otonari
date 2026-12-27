<h1 align="center">Otonari</h1>

<p align="center">
  <img src="packaging/icons/hicolor/scalable/apps/dev.samuelba.Otonari.svg" width="112" alt="Otonari's icon: two rooms side by side, one lit, with a sound wave passing through the wall between them">
</p>

Otonari (お隣, next door, and 音鳴り, sounding) is a music player for Linux that brings Spotify and
Sonos together. Pick the music, the room, and whose Spotify account plays there.

![Otonari's home page in the dark appearance, with playlists in the middle and every room at the side](docs/screenshots/home-dark.png)

<details>
<summary>More pictures</summary>

![What plays now, with the queue next to it](docs/screenshots/playing-dark.png)
![The home page in the light appearance](docs/screenshots/home-light.png)

The web app on a phone:

<p>
  <img src="docs/screenshots/phone-home.png" width="32%" alt="The home page on a phone">
  <img src="docs/screenshots/phone-playing.png" width="32%" alt="What plays now, on a phone">
  <img src="docs/screenshots/phone-rooms.png" width="32%" alt="The rooms on a phone, in the light appearance">
</p>

</details>

## What it does

- Play Spotify on this computer, on Sonos rooms and on Spotify Connect devices
- Control Sonos over your own network, with changes from the Sonos app showing up at once
- Drag songs into another order, in the queue of a Sonos room and in your own playlists
- Save songs, albums and playlists, follow artists, and put songs into playlists of your own, from a menu on each
- Paste a Spotify link into the search to open what it leads to
- Find mixes of what you played most, stations for a song or an artist, and playlists for a mood
- Use a different Spotify account per room, with a volume limit where you want one
- Run as a desktop app, and as a web app for phones and tablets on
  [your own server](docs/server.md)
- Let [your own AI agent](docs/agent.md) play music for you through MCP, if you turn that on

## Before you use it

Otonari is not made, endorsed or supported by Spotify or Sonos.

- You need Spotify Premium and your own client ID from the
  [Spotify developer dashboard](https://developer.spotify.com/dashboard).
- Playing on this computer needs [Spotify Soloist](https://developer.spotify.com/documentation/soloist),
  which you install yourself, with your own key. Every version stops working 90 days after Spotify
  built it, and Otonari tells you before that. Soloist sends crash reports to Spotify, and that
  cannot be turned off.
- The MCP server is off by default. Spotify's
  [developer policy](https://developer.spotify.com/policy) says not to create "an agent or
  assistant" and not to feed its content into AI models. It does not mention MCP, so turning it on
  may break the policy, and Spotify could block your client ID.

## Install it

```sh
curl -fsSL https://samuelba.dev/otonari/install.sh | sh
```

This installs Otonari for you alone, without sudo, in `~/.local`. To remove it:

```sh
curl -fsSL https://samuelba.dev/otonari/install.sh | sh -s -- --uninstall
```

Otonari runs on x86_64 and aarch64 and needs glibc 2.35 or newer, as in Ubuntu 22.04, Debian 12 and
Fedora 36.

### Packages

The [latest release](https://github.com/samuelba/otonari/releases/latest) also has packages:

| | |
|---|---|
| Fedora | `sudo dnf install ./otonari-*.rpm` |
| Debian, Ubuntu | `sudo apt install ./otonari_*.deb` |
| Others | Unpack `otonari-*-linux.tar.gz` and run `./install.sh` in it. It does the same as the command above, without downloading anything |

Before you change from the command or the tarball to a package, uninstall the old one as above, or
the menu keeps opening it. Settings and logins stay.

### After installing

Then open Otonari. It explains how to get a client ID and finds the speakers in your network by
itself. When a firewall keeps speakers from reporting changes, Otonari asks them every few seconds
instead.

For phones and tablets, run the [server](docs/server.md). Its image is
`ghcr.io/samuelba/otonari`.

### Updates

Otonari asks GitHub for a newer release when it starts and once a day while it is open. When there
is one, a notice offers **Update**, and then **Restart**. Nothing is installed unless it is signed
with the release key. In **Settings → About**, **Look now** asks right away, and a switch
turns the daily look off.

From a terminal, `otonari self-update` does the same.

This works when Otonari came from the command or the tarball above. With a package, the notice leads
to the newer one. Version 0.2.0 and older do not update themselves: run the command again once.

### Check the download

The command above compares its download with the release's checksums, and checks their signature too
when `minisign` or `rsign` is installed.

To check a file yourself, use the release's `SHA256SUMS`, which is signed with
[minisign](https://jedisct1.github.io/minisign/). The key is in
[`packaging/minisign.pub`](packaging/minisign.pub):

```sh
minisign -V -p minisign.pub -m SHA256SUMS -x SHA256SUMS.minisig
sha256sum --check --ignore-missing SHA256SUMS
```

GitHub also confirms that a file or image was built from this repository:

```sh
gh attestation verify otonari-*.rpm --repo samuelba/otonari
gh attestation verify oci://ghcr.io/samuelba/otonari:latest --repo samuelba/otonari
```

## Development

```sh
cargo nextest run --workspace
cargo clippy --workspace --all-targets
```

[docs/server.md](docs/server.md) is about the server and its web app,
[docs/agent.md](docs/agent.md) about AI agents, and [docs/sonos.md](docs/sonos.md) explains how
Otonari chooses the Spotify account on Sonos. [docs/release.md](docs/release.md) is about making a
release.

## License

[MIT](LICENSE). The icons in `assets/icons` are from [Lucide](https://lucide.dev), under the
[ISC license](assets/icons/LICENSE.txt). The desktop app contains
[Noto Sans](https://fonts.google.com/noto), under the [Open Font License](assets/fonts/OFL.txt).
