# An AI agent as the DJ

Your own AI agent can choose the music, through the
[Model Context Protocol](https://modelcontextprotocol.io) (MCP). It finds music, plays it in a room
from the right account, and can group rooms, change volumes and set sleep timers. Whatever you
decide here, everything else in Otonari works without it.

## Before you turn it on

It is off until you turn it on in the settings.

- Spotify's [developer policy](https://developer.spotify.com/policy) says not to create "an agent or
  assistant" and not to feed its content into AI models. It does not mention MCP. Turning this on
  may break the policy, and Spotify could block your client ID.
- The agent, and the company that runs its model, learn the names of your rooms and of everybody who
  listens, what plays, and what is in everybody's Spotify library.
- Volume limits count for the agent too. It cannot change them, nor any other setting, and it cannot
  log anybody in or out. It also cannot add to or remove from a library.

## With the desktop app

1. In the settings, under “AI agent”, turn on “Let an agent choose the music”.
2. Enter the command that appears there in a terminal. For Claude Code it is:

   ```sh
   claude mcp add --scope user otonari -- otonari mcp
   ```

Other agents that start MCP servers themselves need the program `otonari` with the argument `mcp`.
It passes everything on to the Otonari that is open, so the window has to stay open. Only programs
that run as you can connect, and turning the switch off disconnects them at once.

## With a server

1. In the web app's settings, under “AI agent”, press “Turn on”.
2. Enter the command that appears there in a terminal. It has the key, which is only shown once:

   ```sh
   claude mcp add --scope user --transport http otonari https://otonari.example.com/mcp \
     --header "Authorization: Bearer YOUR_KEY"
   ```

There is one key at a time. It only opens `/mcp`, not the web app. “New key” ends the old one, and
so does a new password for the household. While the agent is turned off, `/mcp` does not exist.

Agents that only connect with a login of their own, such as the connectors on claude.ai, do not
work: Otonari has a key and no OAuth.

## What to say

- “Play good night music in the kids' bedroom, quietly, and stop after half an hour.”
- “Something calm for cooking, in the kitchen, from my liked songs.”
- “More like this, but without vocals. Add it to the end.”
- “Play Robin's favourites in the living room and the kitchen together.”
- “What is playing, and where?”

Use the whole name of a room, as Otonari shows it: the agent asks when a name does not fit.
It helps when every room that belongs to somebody says so in the settings. Then the kids' bedroom
plays from the kids' account by itself, and keeps to their volume limit. In other rooms, say whose
account to use.
