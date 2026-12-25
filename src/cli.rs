//! Command line parsing. Everything after the options is the command to run.

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub cores: usize,
    pub screen: Option<String>,
    pub network: bool,
    pub gpu: bool,
    pub pause: bool,
    pub games: Vec<String>,
    pub ignore: Vec<String>,
    pub resume_after: u64,
    pub quiet: bool,
    pub command: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            cores: 2,
            screen: None,
            network: true,
            gpu: false,
            pause: true,
            games: Vec::new(),
            ignore: Vec::new(),
            resume_after: 5,
            quiet: false,
            command: Vec::new(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Run(Options),
    /// Print which games are running and exit.
    Games(Options),
    Help,
    Version,
}

pub const HELP: &str = "\
Run tests and builds out of sight, and freeze them while you play a game.

Usage: backseat [OPTIONS] [--] COMMAND [ARGS...]
       backseat [OPTIONS] --games

Options:
  --cores N          CPU cores the command may use (default 2)
  --screen WxH       Give the command its own invisible X11 screen (needs xvfb-run)
  --no-net           No network
  --gpu              Let the command see the graphics card
  --no-pause         Do not freeze the command while a game runs
  --game NAME        Also treat this program as a game (repeatable)
  --ignore NAME      Never treat this program as a game (repeatable)
  --resume-after S   Seconds without a game before the command goes on (default 5)
  --games            Show the games that are running now, then exit
  -q, --quiet        Do not print when the command is frozen or resumed
  -h, --help         Show this help
  -V, --version      Show the version
";

fn number<T: std::str::FromStr>(option: &str, value: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("{option} needs a whole number, not '{value}'"))
}

fn screen_size(value: &str) -> Result<String, String> {
    let valid = value
        .split_once('x')
        .is_some_and(|(w, h)| [w, h].iter().all(|n| n.parse::<u16>().is_ok_and(|n| n > 0)));
    if valid {
        Ok(value.to_string())
    } else {
        Err(format!(
            "--screen needs a size like 1280x720, not '{value}'"
        ))
    }
}

pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Action, String> {
    let mut options = Options::default();
    let mut list_games = false;
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        // both "--cores 4" and "--cores=4"
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => {
                (name.to_string(), Some(value.to_string()))
            }
            _ => (arg.clone(), None),
        };
        let takes_value = matches!(
            name.as_str(),
            "--cores" | "--screen" | "--game" | "--ignore" | "--resume-after"
        );
        if takes_value {
            let value = inline
                .or_else(|| args.next())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("{name} needs a value"))?;
            match name.as_str() {
                "--cores" => {
                    options.cores = number(&name, &value)?;
                    if options.cores == 0 {
                        return Err("--cores needs at least 1".into());
                    }
                }
                "--screen" => options.screen = Some(screen_size(&value)?),
                "--game" => options.games.push(value),
                "--ignore" => options.ignore.push(value),
                _ => options.resume_after = number(&name, &value)?,
            }
            continue;
        }

        match arg.as_str() {
            "-h" | "--help" => return Ok(Action::Help),
            "-V" | "--version" => return Ok(Action::Version),
            "-q" | "--quiet" => options.quiet = true,
            "--no-net" => options.network = false,
            "--no-pause" => options.pause = false,
            "--gpu" => options.gpu = true,
            "--games" => list_games = true,
            "--" => {
                options.command.extend(args);
                break;
            }
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            _ => {
                options.command.push(arg);
                options.command.extend(args);
                break;
            }
        }
    }

    if list_games {
        Ok(Action::Games(options))
    } else if options.command.is_empty() {
        Err("no command given, try: backseat -- make test".into())
    } else {
        Ok(Action::Run(options))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<Action, String> {
        parse(args.iter().map(|a| a.to_string()))
    }

    fn options(args: &[&str]) -> Options {
        match run(args) {
            Ok(Action::Run(options)) => options,
            other => panic!("expected a run, got {other:?}"),
        }
    }

    #[test]
    fn options_after_the_command_belong_to_the_command() {
        let o = options(&["--cores", "4", "make", "--no-net", "-q"]);
        assert_eq!(o.cores, 4);
        assert!(o.network && !o.quiet);
        assert_eq!(o.command, ["make", "--no-net", "-q"]);
    }

    #[test]
    fn double_dash_allows_a_command_that_looks_like_an_option() {
        assert_eq!(options(&["--", "--odd"]).command, ["--odd"]);
    }

    #[test]
    fn values_can_be_inline_and_repeated() {
        let o = options(&["--game=doom", "--game", "quake", "--screen=800x600", "true"]);
        assert_eq!(o.games, ["doom", "quake"]);
        assert_eq!(o.screen.as_deref(), Some("800x600"));
    }

    #[test]
    fn mistakes_are_explained() {
        for (args, text) in [
            (vec![], "no command"),
            (vec!["--cores", "0", "true"], "at least 1"),
            (vec!["--cores", "many", "true"], "whole number"),
            (vec!["--cores"], "needs a value"),
            (vec!["--screen", "big", "true"], "size like"),
            (vec!["--screen", "0x600", "true"], "size like"),
            (vec!["--what", "true"], "unknown option"),
        ] {
            let error = run(&args).unwrap_err();
            assert!(error.contains(text), "{args:?} gave: {error}");
        }
    }

    #[test]
    fn listing_games_needs_no_command() {
        assert!(matches!(run(&["--games"]), Ok(Action::Games(_))));
    }
}
