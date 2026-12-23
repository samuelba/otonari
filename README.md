<h1 align="center">Otonari</h1>

<p align="center">
  <img src="packaging/icons/hicolor/scalable/apps/dev.samuelba.Otonari.svg" width="112" alt="Otonari's icon: two rooms side by side, one lit, with a sound wave passing through the wall between them">
</p>

Otonari (お隣, next door, and 音鳴り, sounding) is a music player for Linux that brings Spotify and
Sonos together. Pick the music, the room, and whose Spotify account plays there.

> [!NOTE]
> Otonari is in early development. There is nothing to install yet.

## What it will do

- Play Spotify on this computer, on Sonos rooms and on Spotify Connect devices
- Control Sonos over your own network, with changes from the Sonos app showing up at once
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

## Development

```sh
cargo nextest run --workspace
cargo clippy --workspace --all-targets
```

[docs/server.md](docs/server.md) is about the server and its web app,
[docs/agent.md](docs/agent.md) about AI agents, and [docs/sonos.md](docs/sonos.md) explains how
Otonari chooses the Spotify account on Sonos.

## License

[MIT](LICENSE). The icons in `assets/icons` are from [Lucide](https://lucide.dev), under the
[ISC license](assets/icons/LICENSE.txt).
