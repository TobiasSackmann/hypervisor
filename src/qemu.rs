mod qmp;

use std::{
    io::ErrorKind,
    io::{self, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Child, Command},
    thread,
    thread::sleep,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

struct RunningVm {
    child: Child,
    qmp: qmp::Qmp,
    runtime: tempfile::TempDir,
}

impl RunningVm {
    fn status(&mut self) -> Result<String> {
        query_status(&mut self.qmp)
    }

    fn console_path(&self) -> std::path::PathBuf {
        self.runtime.path().join("console.sock")
    }
    fn pause(&mut self) -> Result<()> {
        pause_vm(&mut self.qmp)
    }
    fn resume(&mut self) -> Result<()> {
        resume_vm(&mut self.qmp)
    }
    fn shutdown(&mut self) -> Result<()> {
        shutdown_vm(&mut self.qmp, &mut self.child)
    }
    fn force_stop(&mut self) -> Result<()> {
        force_stop_vm(&mut self.child)
    }
}

/// Starts one x86-64 live VM and runs the foreground control prompt.
/// Guest console access uses a separate Unix socket; persistent management is not yet implemented.
pub fn run(iso: &Path) -> Result<()> {
    let mut running_vm = start(iso)?;
    eprintln!(
        "Guest console socket: {}",
        running_vm.console_path().display()
    );

    let result = control_vm(&mut running_vm);

    if let Err(error) = result {
        // Fatal control errors must terminate and reap QEMU.
        // Retain the runtime directory if cleanup fails, for diagnosis/recovery.
        if let Err(cleanup) = terminate(&mut running_vm.child) {
            let path = running_vm.runtime.keep();
            return Err(error.context(format!(
                "QEMU cleanup failed: {cleanup:#}; runtime retained at {}",
                path.display()
            )));
        }
        return Err(error);
    }
    Ok(())
}

fn start(iso: &Path) -> Result<RunningVm, anyhow::Error> {
    ensure!(
        iso.is_file(),
        "ISO is not a regular file: {}",
        iso.display()
    );
    let iso = iso.canonicalize().context("resolve ISO path")?;
    let runtime = tempfile::Builder::new()
        .prefix("hypervisor-")
        .tempdir_in("/tmp")
        .context("create VM runtime directory")?;
    let qmp_socket = runtime.path().join("qmp.sock");
    let endpoint = format!("unix:{},server=on,wait=off", qmp_socket.display());
    let console_socket = runtime.path().join("console.sock");
    let console_endpoint = format!("unix:{},server=on,wait=off", console_socket.display());

    let mut child = Command::new("qemu-system-x86_64")
        .args(["-accel", "kvm", "-m", "256", "-smp", "1", "-cdrom"])
        .arg(&iso)
        .args(["-boot", "order=d", "-nic", "none"])
        .args(["-display", "none", "-monitor", "none"])
        .args(["-serial", &console_endpoint])
        .args(["-qmp", &endpoint])
        .spawn()
        .context("start QEMU")?;
    let qmp = (|| -> Result<qmp::Qmp> {
        let stream = connect_qmp(&qmp_socket, &mut child)?;
        let mut qmp = qmp::Qmp::new(stream)?;
        query_version(&mut qmp)?;
        Ok(qmp)
    })();

    match qmp {
        Ok(qmp) => Ok(RunningVm {
            child,
            qmp,
            runtime,
        }),
        Err(error) => {
            if let Err(cleanup) = terminate(&mut child) {
                let path = runtime.keep();
                return Err(error.context(format!(
                    "QEMU cleanup failed: {cleanup:#}; runtime retained at {}",
                    path.display()
                )));
            }
            Err(error)
        }
    }
}

fn control_vm(vm: &mut RunningVm) -> Result<()> {
    loop {
        if let Some(exit_status) = vm.child.try_wait().context("check QEMU process")? {
            ensure!(
                exit_status.success(),
                "QEMU exited unsuccessfully: {exit_status}"
            );
            return Ok(());
        }
        print!("hypervisor> ");
        io::stdout().flush()?;
        let mut input = String::new();
        let bytes_read = io::stdin().read_line(&mut input)?;
        ensure!(bytes_read > 0, "control input closed");

        let help_text = "Available commands: status, help, pause, resume, shutdown, force-stop";

        let command_result: Result<()> = match input.trim() {
            "status" => vm.status().map(|status| {
                eprintln!("QMP VM status: {status}");
            }),
            "help" => {
                eprintln!("{help_text}");
                Ok(())
            }
            "pause" => vm.pause(),
            "resume" => vm.resume(),
            "shutdown" => vm.shutdown(),
            "force-stop" => return vm.force_stop(),
            "" => Ok(()), // Ignore empty input,
            _ => {
                eprintln!("Unknown command. {help_text}");
                Ok(())
            }
        };
        if let Err(error) = command_result {
            if error.is::<qmp::CommandRejected>() {
                eprintln!("Command rejected: {error}");
            } else {
                return Err(error);
            }
        }
    }
}

fn force_stop_vm(child: &mut Child) -> Result<(), anyhow::Error> {
    terminate(child)
}

fn shutdown_vm(qmp: &mut qmp::Qmp, child: &mut Child) -> Result<(), anyhow::Error> {
    qmp.execute("system_powerdown")?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(exit_status) = child.try_wait().context("check QEMU process")? {
            ensure!(
                exit_status.success(),
                "QEMU exited unsuccessfully: {exit_status}"
            );
            return Ok(());
        }
        if Instant::now() >= deadline {
            eprintln!("Shutdown timed out. Returning to the prompt.");
            return Ok(());
        }
        sleep(Duration::from_millis(20));
    }
}

fn query_status(qmp: &mut qmp::Qmp) -> Result<String, anyhow::Error> {
    let status = qmp.execute("query-status")?;
    let status = status["status"]
        .as_str()
        .context("QMP status missing status string")?;
    Ok(status.to_owned())
}

fn pause_vm(qmp: &mut qmp::Qmp) -> Result<(), anyhow::Error> {
    qmp.execute("stop")?;
    Ok(())
}

fn resume_vm(qmp: &mut qmp::Qmp) -> Result<()> {
    qmp.execute("cont")?;
    Ok(())
}

fn query_version(qmp: &mut qmp::Qmp) -> Result<(), anyhow::Error> {
    let version = qmp.execute("query-version")?;
    let major = version["qemu"]["major"]
        .as_u64()
        .context("QMP version missing major number")?;
    let minor = version["qemu"]["minor"]
        .as_u64()
        .context("QMP version missing minor number")?;
    let micro = version["qemu"]["micro"]
        .as_u64()
        .context("QMP version missing micro number")?;
    eprintln!("QEMU version: {major}.{minor}.{micro}");
    Ok(())
}

fn connect_qmp(qmp_socket: &Path, child: &mut Child) -> Result<UnixStream> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().context("check QEMU startup")? {
            bail!("QEMU exited before QMP was ready: {status}");
        }
        match UnixStream::connect(qmp_socket) {
            Ok(stream) => return Ok(stream),
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::ConnectionRefused
                ) =>
            {
                ensure!(Instant::now() < deadline, "timed out connecting to QMP");
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error).context("connect to QMP"),
        }
    }
}

fn terminate(child: &mut Child) -> Result<()> {
    if child
        .try_wait()
        .context("Check if QEMU is still running")?
        .is_none()
    {
        child.kill().context("Terminate running QEMU")?;
    }
    child
        .wait()
        .context("wait for QEMU exit and reap process")?;
    Ok(())
}
