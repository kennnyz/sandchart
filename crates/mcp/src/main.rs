//! `sandchart-mcp`: the Sandchart MCP server over stdio. Stdout carries only JSON-RPC;
//! everything else goes to stderr.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use rmcp::ServiceExt;
use sandchart_data::modules;
use sandchart_engine::Engine;
use sandchart_mcp::{Preset, ReplayAgent, Sandchart};

const USAGE: &str = "\
Usage: sandchart-mcp [--data-dir <dir>]
       sandchart-mcp [--data-dir <dir>] --replay-agent
                     [--pair <source>/<symbol> --base <timeframe> --start <unix ms>
                      [--no-anonymize] [--allow-short]]

The Sandchart MCP server. Speaks the Model Context Protocol over stdin and stdout;
start it from an MCP client, e.g. `claude mcp add sandchart -- sandchart-mcp`.

Options:
  --data-dir <dir>  Use this data folder instead of the app's
  --replay-agent    Serve only the replay session tools, for an agent that trades a
                    replay bar by bar and must never see a bar after the cut
  --pair <source>/<symbol>, --base <timeframe>, --start <unix ms>
                    With --replay-agent, preset the session (all three together, e.g.
                    --pair binance/BTCUSDT --base 4h --start 1735689600000): the agent
                    begins it with no arguments and, anonymized, never learns the pair
                    or the dates
  --no-anonymize    Show the preset session's pair, dates and prices to the agent
  --allow-short     Allow sell trades in the preset session
  -h, --help        Show this help
  -V, --version     Show the version";

/// The app's folders (`directories::ProjectDirs`, as in the Tauri shell), or `--data-dir`.
struct Dirs {
    data: PathBuf,
    cache: Option<PathBuf>,
    replay_agent: bool,
    preset: Option<Preset>,
}

enum Args {
    Run(Dirs),
    Help,
    Version,
}

fn parse(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Args, String> {
    let mut data = None;
    let mut replay_agent = false;
    let (mut pair, mut base, mut start) = (None, None, None);
    let (mut no_anonymize, mut allow_short) = (false, false);
    let value = |args: &mut dyn Iterator<Item = std::ffi::OsString>, what: &str| {
        args.next()
            .and_then(|v| v.into_string().ok())
            .ok_or_else(|| what.to_owned())
    };
    let mut seen: Vec<String> = Vec::new();
    while let Some(arg) = args.next() {
        if let Some(flag) = arg.to_str().filter(|f| f.starts_with("--")) {
            if seen.iter().any(|f| f == flag) {
                return Err(format!("{flag} is given twice; give it once"));
            }
            seen.push(flag.to_owned());
        }
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Args::Help),
            Some("-V" | "--version") => return Ok(Args::Version),
            Some("--data-dir") => {
                let dir = args.next().ok_or("--data-dir needs a folder")?;
                data = Some(PathBuf::from(dir));
            }
            Some("--replay-agent") => replay_agent = true,
            Some("--pair") => pair = Some(value(&mut args, "--pair needs <source>/<symbol>")?),
            Some("--base") => base = Some(value(&mut args, "--base needs a timeframe code")?),
            Some("--start") => {
                start = Some(value(
                    &mut args,
                    "--start needs a time in Unix milliseconds",
                )?);
            }
            Some("--no-anonymize") => no_anonymize = true,
            Some("--allow-short") => allow_short = true,
            _ => return Err(format!("unknown argument {arg:?}\n\n{USAGE}")),
        }
    }
    let preset = preset(
        replay_agent,
        [&pair, &base, &start],
        no_anonymize,
        allow_short,
    )?;
    let app = directories::ProjectDirs::from("", "", "Sandchart");
    let cache = app.as_ref().map(|d| d.cache_dir().join("indicators"));
    let data = match data {
        Some(d) => d,
        None => app
            .ok_or("cannot find the OS data directory; pass --data-dir")?
            .data_dir()
            .to_path_buf(),
    };
    Ok(Args::Run(Dirs {
        data,
        cache,
        replay_agent,
        preset,
    }))
}

/// The preset session of the flags `--pair`, `--base`, `--start` (all or none) and the
/// switches, which all need `--replay-agent`.
fn preset(
    replay_agent: bool,
    [pair, base, start]: [&Option<String>; 3],
    no_anonymize: bool,
    allow_short: bool,
) -> Result<Option<Preset>, String> {
    let named = [
        ("--pair", pair.is_some()),
        ("--base", base.is_some()),
        ("--start", start.is_some()),
        ("--no-anonymize", no_anonymize),
        ("--allow-short", allow_short),
    ];
    let given: Vec<&str> = named.iter().filter(|(_, g)| *g).map(|(n, _)| *n).collect();
    if given.is_empty() {
        return Ok(None);
    }
    if !replay_agent {
        return Err(format!(
            "{} can only be used with --replay-agent",
            given.join(", ")
        ));
    }
    let (Some(pair), Some(base), Some(start)) = (pair, base, start) else {
        let missing: Vec<&str> = named[..3]
            .iter()
            .filter(|(_, g)| !*g)
            .map(|(n, _)| *n)
            .collect();
        return Err(format!(
            "a preset session needs --pair, --base and --start together; missing: {}",
            missing.join(", ")
        ));
    };
    Preset::parse(pair, base, start, !no_anonymize, allow_short).map(Some)
}

async fn run(dirs: Dirs) -> Result<(), String> {
    std::fs::create_dir_all(&dirs.data)
        .map_err(|e| format!("cannot create {}: {e}", dirs.data.display()))?;
    let engine = Engine::open_modules_secondary(
        &dirs.data,
        dirs.cache.as_deref(),
        modules::REGISTRY,
        Arc::new(modules::providers),
    )
    .map_err(|e| format!("cannot open {}: {e}", dirs.data.display()))?;
    let engine = Arc::new(engine);
    // The app switches the modules; this process follows within two seconds.
    let follower = engine.clone();
    tokio::spawn(async move { follower.run_modules().await });
    let started = |e| format!("the MCP session did not start: {e}");
    let failed = |e| format!("the MCP session failed: {e}");
    if dirs.replay_agent {
        let agent = ReplayAgent::with_preset(engine, dirs.preset);
        let service = agent
            .clone()
            .serve(rmcp::transport::stdio())
            .await
            .map_err(started)?;
        // However the connection ended, a session left open is ended for the app.
        let waited = service.waiting().await;
        let ended = agent.shutdown().await;
        waited.map_err(failed)?;
        ended.map_err(|e| format!("the replay session could not be ended: {e}"))?;
    } else {
        let service = Sandchart::new(engine)
            .serve(rmcp::transport::stdio())
            .await
            .map_err(started)?;
        service.waiting().await.map_err(failed)?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let dirs = match parse(std::env::args_os().skip(1)) {
        Ok(Args::Run(dirs)) => dirs,
        Ok(Args::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(Args::Version) => {
            println!("sandchart-mcp {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("sandchart-mcp: {e}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("sandchart-mcp: cannot start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(run(dirs));
    // A pending stdin read cannot be cancelled; do not wait for it on the way out.
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sandchart-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(args: &[&str]) -> Result<Dirs, String> {
        let all = ["--data-dir", "/tmp/sandchart-test"].iter().chain(args);
        match parse(all.map(std::ffi::OsString::from))? {
            Args::Run(d) => Ok(d),
            _ => panic!("not a run"),
        }
    }

    #[test]
    fn preset_flags_need_replay_agent_and_come_together() {
        let pair = [
            "--pair",
            "binance/BTCUSDT",
            "--base",
            "4h",
            "--start",
            "1735689600000",
        ];
        let d = run_args(&[&["--replay-agent"], &pair[..]].concat()).unwrap();
        assert!(d.replay_agent);
        let p = d.preset.unwrap();
        assert_eq!(
            (p.source.as_str(), p.symbol.as_str(), p.base.code(), p.start),
            ("binance", "BTCUSDT", "4h", 1_735_689_600_000)
        );
        assert!(p.anonymize && !p.allow_short);
        let d = run_args(
            &[
                &["--replay-agent", "--no-anonymize", "--allow-short"],
                &pair[..],
            ]
            .concat(),
        )
        .unwrap();
        let p = d.preset.unwrap();
        assert!(!p.anonymize && p.allow_short);
        assert_eq!(run_args(&["--replay-agent"]).unwrap().preset, None);

        let err = |args: &[&str]| run_args(args).err().unwrap();
        assert_eq!(
            err(&pair),
            "--pair, --base, --start can only be used with --replay-agent"
        );
        assert_eq!(
            err(&["--allow-short"]),
            "--allow-short can only be used with --replay-agent"
        );
        assert_eq!(
            err(&[
                "--replay-agent",
                "--pair",
                "binance/BTCUSDT",
                "--base",
                "4h"
            ]),
            "a preset session needs --pair, --base and --start together; missing: --start"
        );
        assert_eq!(
            err(&["--replay-agent", "--allow-short"]),
            "a preset session needs --pair, --base and --start together; missing: --pair, \
             --base, --start"
        );
        let with = |k: &str, v: &str| {
            let mut a: Vec<&str> = vec!["--replay-agent"];
            for (i, x) in pair.iter().enumerate() {
                a.push(if i > 0 && pair[i - 1] == k { v } else { x });
            }
            err(&a)
        };
        assert_eq!(
            with("--pair", "BTCUSDT"),
            "--pair must be <source>/<symbol>, e.g. binance/BTCUSDT, not \"BTCUSDT\""
        );
        assert_eq!(
            with("--pair", "binance/"),
            "the symbol of --pair must be 1 to 64 bytes"
        );
        assert_eq!(
            with("--start", "soon"),
            "--start must be a time in Unix milliseconds, not \"soon\""
        );
        assert!(with("--base", "7h").starts_with("unknown timeframe \"7h\""));
        assert_eq!(
            err(&["--replay-agent", "--pair"]),
            "--pair needs <source>/<symbol>"
        );
        assert_eq!(
            err(&[&["--replay-agent", "--pair", "binance/ETHUSDT"], &pair[..]].concat()),
            "--pair is given twice; give it once"
        );
        assert_eq!(
            err(&["--replay-agent", "--replay-agent"]),
            "--replay-agent is given twice; give it once"
        );
        for bad in ["-1", "+5", "1.5", "", "99999999999999999999"] {
            assert_eq!(
                with("--start", bad),
                format!("--start must be a time in Unix milliseconds, not {bad:?}")
            );
        }
    }
}
