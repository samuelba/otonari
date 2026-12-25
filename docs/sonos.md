# Spotify accounts on Sonos

Sonos can have several Spotify accounts linked, and its local UPnP API can play from any of them.
This is not documented by Sonos. The notes below come from tests on S2 speakers with firmware
86.12 in December 2026.

## The token chooses the account

`AddURIToQueue` takes a URI and DIDL-Lite metadata. Both seem to name an account:

- the URI ends in `sn=<serial>`
- the metadata has `SA_RINCON2311_X_#Svc2311-<token>-Token`

When a token is present, it decides, and Sonos rewrites `sn` to match:

| Sent | Stored in the queue |
|---|---|
| token of account A, any `sn` or none | `sn` of account A |
| token `0`, any `sn` or none | `sn` of the default account |
| unknown token | `sn` of the **default account**, without an error |
| no token, `sn` of a linked account | the same `sn` |

So a wrong token does not fail. It plays from somebody else's account. Otonari reads the `sn` back
after queueing and stops if it is not the expected one.

## Finding the accounts

`/status/accounts` lists nothing on this firmware. Sonos favorites (`FV:2`) carry the token of the
account that saved them, so Otonari collects tokens there and asks whose each one is. The `sn` in a
favorite can be out of date. The one Sonos stores after queueing is right.

## Changing the queue safely

The Sonos app and Otonari can change the same queue at the same moment. The queue has a version,
`UpdateID`, which every change raises by one, no matter how many tracks it adds. `Browse` reports it.
A change that names an outdated version is refused with error 1028 and does nothing. `0` skips the
check, so Otonari never sends it.

`AddMultipleURIsToQueue` takes the same check and accepts a token per track. It accepted 16 items and
refused 50 with error 402. Each track takes the speaker about 80 ms, so Otonari starts to play after
the first item and adds the rest meanwhile.

`ReorderTracksInQueue` puts tracks in front of the one at `InsertBefore`, counted from 1 before the
move. One more than the length of the queue means the end. It takes the same check, but its answer
does not have the new version.

## Events

Speakers send their state right after `SUBSCRIBE`. `AVTransport` events do not include the position,
so Otonari asks for it. A speaker that cannot reach Otonari, for example because of a firewall, is
polled instead.

## Crossfade

`SetCrossfadeMode` turns it on or off for a whole group, at the speaker that leads it. There is no
length to choose. Events have it as `CurrentCrossfadeMode`.

## Songs that do not play

A speaker skips a song it cannot play, or stops, and says why only in an `AVTransport` event:
`TransportStatus` is an error, and `TransportErrorDescription` has the title, as in
`4,2311,<title>,Spotify,x-sonos-spotify:…,,0`. When it is asked with `GetTransportInfo`, it answers
`OK`. Otonari shows two of these errors in its own words:

- `ERROR_SONOS_STREAM_LIMIT`: the same Spotify account also plays somewhere else.
- `ERROR_ACCESS_DENIED`: Spotify does not let the account play this song.

Skipping past either end of the queue is refused with error 711. Music that does not exist, or is
private to somebody else, is refused with error 800.

## The sleep timer

The speaker counts by itself, up to 23:59:00, so the timer works while Otonari is closed. In two
tests the music stopped 45 seconds after the timer had reached zero.

## Leaving a group

`BecomeCoordinatorOfStandaloneGroup` stops the music even in a room that is already alone. Otonari
does not send it there.

When the leader of a group leaves, another room goes on with the music and gets a copy of the queue.
The answer names it in `DelegatedGroupCoordinatorID`. With a Play:1 that took 6.6 seconds. A list
that is still being added goes on in that room.

Music that is still loading (`TRANSITIONING`) stops in the other rooms when the leader leaves. So
Otonari waits until it plays, for up to 5 seconds.

## Starting a song quickly

While an older speaker (Play:1, Play:3) plays, it needs about a second for every track that is added,
and answers nothing else meanwhile, not even a pause. While it is paused, it adds one in 0.1 seconds.
So Otonari pauses the old music first. The rest of the wait, a bit more than a second, is the speaker
loading the music.

- **Albums and playlists** of up to 100 tracks are handed over whole. That takes less than half a
  second for 50 tracks, but 4 seconds for 570. Otonari then looks for the chosen track and jumps to
  it. When Sonos cannot read a playlist, for example because it is private to somebody else, its
  tracks are added one by one, as below.
- **Longer lists** would take too long, and Sonos refuses Liked Songs as a whole (error 800). Five
  tracks are added before the first one plays. The others follow in the background, the first after 10
  seconds and then one every 5 seconds, so that the speaker still answers quickly. A list of 200
  tracks is complete after about 20 minutes. If Otonari is closed earlier, the list stays shorter.

Somebody who skips to a song that is not there yet gets it at once: Otonari adds it and skips again.

The background work ends when somebody chooses other music or clears the queue, also in the Sonos app.
Tracks that are added to the queue meanwhile stay where they were put.

A newer choice replaces one that is still being prepared. Nothing waits for its turn.
