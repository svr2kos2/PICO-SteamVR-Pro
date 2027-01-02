#[cfg(windows)]
mod adb;
#[cfg(windows)]
mod alignment;
#[cfg(any(windows, test))]
mod audio;
#[cfg(windows)]
mod audio_live;
#[cfg(windows)]
mod endpoints;
#[cfg(windows)]
mod face;
#[cfg(windows)]
mod gestures;
#[cfg(windows)]
mod ipc;
mod probe;
#[cfg(windows)]
mod processes;
#[cfg(all(windows, target_arch = "x86_64"))]
mod session;
#[cfg(any(windows, test))]
mod settings;
#[cfg(windows)]
mod steamvr;
#[cfg(windows)]
mod stream;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        #[cfg(windows)]
        Some("serve") => {
            let mut option = args.next();
            let managed = option.as_deref() == Some("--managed");
            if managed {
                option = args.next();
            }
            let state_dir = match option.as_deref() {
                None => None,
                Some("--state-dir") => {
                    Some(PathBuf::from(args.next().ok_or("missing state directory")?))
                }
                _ => return Err("expected --managed or --state-dir <directory>".into()),
            };
            if args.next().is_some() {
                return Err("unexpected argument".into());
            }
            steamvr::shaders::recover();
            Ok(ipc::serve(state_dir, managed)?)
        }
        Some("probe") => {
            let mut port = 37695;
            let mut producer = None;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--port" => port = args.next().ok_or("missing port")?.parse::<u16>()?,
                    "--native" => {
                        producer = Some(
                            PathBuf::from(args.next().ok_or("missing native probe path")?)
                                .canonicalize()?,
                        )
                    }
                    _ => return Err(format!("unknown probe option {arg}").into()),
                }
            }
            probe::serve(port, producer.as_deref())
        }
        Some("--help") | None => {
            println!(
                "psvrp-core serve [--managed] [--state-dir <dir>] (Windows)\npsvrp-core probe [--port 37695] [--native <pvr1-probe.exe>]"
            );
            Ok(())
        }
        _ => Err("unknown command, see --help".into()),
    }
}
