# backseat

Run tests and builds on your gaming PC without them getting in the way.

```
backseat -- make test
```

- **Out of sight.** The command can't open windows on your desktop, play sound or use your graphics card. Need a screen for GUI tests? `--screen 1280x720` gives it an invisible one.
- **Out of the way.** Lowest CPU and disk priority, on two cores.
- **Frozen while you play.** Start a game and the command stops completely. Close the game and it carries on where it was. If a game is already running, it waits before starting.

```
$ backseat -- cargo test
backseat: frozen, steam:570 is running
backseat: no game running, going on
```

## Install

Linux with systemd, plus `bubblewrap` and `util-linux`. `--screen` also needs `xvfb-run`.

Download it from [the latest release](https://github.com/cheroosky/backseat/releases/latest), or build it with Rust 1.74 or newer:

```
cargo install --git https://github.com/cheroosky/backseat
```

## Options

| Option | What it does |
| --- | --- |
| `--cores N` | CPU cores the command may use (default 2) |
| `--screen WxH` | Give the command its own invisible X11 screen |
| `--no-net` | No network |
| `--gpu` | Let the command see the graphics card |
| `--no-pause` | Don't freeze while a game runs |
| `--game NAME` | Also treat this program as a game |
| `--ignore NAME` | Never treat this program as a game |
| `--resume-after S` | Seconds without a game before going on (default 5) |
| `--games` | Show which games it sees right now |
| `-q` | Don't print when it freezes or resumes |

The exit code is the one from your command, or 125 if backseat itself failed.

## Which games it sees

Steam games, Windows games in Wine or Proton, anything started with umu, and Sober. Native games from outside Steam need `--game NAME`. Any other Windows program counts as a game too, so use `--ignore NAME` for the ones that aren't.

## How it works

The command runs in its own systemd scope, which is a cgroup. Once a second backseat looks through `/proc` for games and writes to `cgroup.freeze`, so the kernel stops every process in there at once. That covers child processes, and programs can't ignore it the way they can ignore some signals. bubblewrap hides the sockets for Wayland, X11, sound and D-Bus.

Two details worth knowing:

- It only freezes after checking that the process has moved into the new scope. Before that it is still in your terminal's cgroup, and freezing that one would hang the terminal.
- Processes in its own scope never count as games. Otherwise a test that starts Wine would freeze itself for good.

## Limits

- **Not a security sandbox.** The command can still read and write your files. Don't use it for programs you don't trust.
- Frozen programs keep their memory.
- Time keeps going while frozen, so tests with timeouts and open network connections can fail after a long game.

## Tests

`cargo test` runs the real program, including freezing it with a fake game. That part is skipped without a systemd login session, unless `BACKSEAT_NEED_SESSION` is set.

MIT license
