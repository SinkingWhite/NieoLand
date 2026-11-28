# SMTC verification fixture

Build from the repository root with a separate target directory.

```powershell
$fixtureTarget = Join-Path $env:TEMP 'nieoland-smtc-target'
cargo build --release --locked --manifest-path scripts/smtc-fixture/Cargo.toml --target-dir $fixtureTarget
$fixture = Join-Path $fixtureTarget 'release/nieoland-smtc-fixture.exe'
& $fixture --seconds 90
```

The fixture registers a real Windows SMTC session using WinRT MediaPlayer. It plays a generated silent WAV and publishes a synthetic title, artist and duration. It has no visible window and needs no mouse or keyboard input. It closes the player and deletes the generated WAV when the timer expires. The output reports whether Windows selected the fixture as the current session.

To verify the session from another terminal while the timer runs, execute `& $fixture --probe`. The verification prints the fixture's title, artist, playback state and timeline.

For synced lyrics and the wider capsule, execute `& $fixture --seconds 90 --lyrics` and verify with `& $fixture --lyrics --probe`. This mode publishes the metadata for Amazing Grace by Judy Collins with a 225-second duration, while the underlying audio stays synthetic and silent. The fixture starts the timeline at 13 seconds. LRCLIB's exact lookup returned synced lyrics under entry 9198272, with timestamps including 00:14.83 and 00:25.58. This mode depends on the app reaching LRCLIB.
