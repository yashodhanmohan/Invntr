//! `bench`: the lab's old name. It runs `invntr` from the same folder with the same arguments, so
//! setups and scripts written for Bench keep working.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let me = std::env::current_exe().expect("bench: cannot find its own path");
    let invntr = me.with_file_name(if cfg!(windows) { "invntr.exe" } else { "invntr" });
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = Command::new(&invntr).args(&args).exec();
        eprintln!("bench: cannot start {}: {err}", invntr.display());
        ExitCode::from(127)
    }
    #[cfg(not(unix))]
    match Command::new(&invntr).args(&args).status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("bench: cannot start {}: {e}", invntr.display());
            ExitCode::from(127)
        }
    }
}
