//! System audio on Linux: `pw-record` recording the default PipeWire sink.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// A running `pw-record` process writing the system audio WAV.
pub struct SystemAudio(Child);

impl SystemAudio {
    /// Starts capturing into `path`. `None` when PipeWire, `wpctl`,
    /// `pw-record` or a default sink is missing; the recording continues
    /// mic-only.
    ///
    /// Call it from a thread that lives as long as martin: the capture stops
    /// when that thread ends. `start_recording` is a synchronous command, and
    /// Tauri runs those on the main thread.
    pub fn start(path: &Path, sample_rate: u32, channels: u16) -> Option<SystemAudio> {
        let serial = default_sink_serial()?;
        let args = pw_record_args(&serial, path, sample_rate, channels);
        recorder("pw-record", args).spawn().ok().map(SystemAudio)
    }

    /// Sends SIGTERM and returns at once. `Child::kill` would send SIGKILL,
    /// which leaves the WAV header unwritten and the file unreadable.
    pub fn request_stop(&mut self) {
        // SAFETY: We send SIGTERM to a child process we spawned.
        // The PID is valid because we hold the Child handle and haven't called wait() yet.
        unsafe {
            libc::kill(self.0.id() as i32, libc::SIGTERM);
        }
    }

    /// Blocks until `pw-record` has exited and the WAV file is complete.
    pub fn wait(mut self) {
        match self.0.wait() {
            Ok(status) if !status.success() => {
                log::warn!("pw-record exited with status: {}", status);
            }
            Err(e) => {
                log::warn!("failed to wait for pw-record: {}", e);
            }
            _ => {}
        }
    }
}

/// A silent background process that never outlives the calling thread.
fn recorder(program: &str, args: Vec<OsString>) -> Command {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    stop_with_this_thread(&mut command);
    command
}

/// Makes the kernel send SIGTERM to the process when the calling thread ends.
/// It covers every way martin can go away, a crash and SIGKILL included, which
/// no code of ours could.
fn stop_with_this_thread(command: &mut Command) {
    let martin = std::process::id();
    let request = move || {
        // SAFETY: both are plain system calls, with no memory involved.
        let (result, parent) = unsafe {
            (
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong),
                libc::getppid(),
            )
        };
        if result != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // Gone before the request was made: the signal would never come.
        if parent as u32 != martin {
            return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
        }
        Ok(())
    };
    // SAFETY: the closure runs between fork and exec, where only
    // async-signal-safe calls are allowed. It makes two system calls and
    // allocates nothing.
    unsafe {
        command.pre_exec(request);
    }
}

fn default_sink_serial() -> Option<String> {
    let output = Command::new("wpctl")
        .args(["inspect", "@DEFAULT_AUDIO_SINK@"])
        .output()
        .ok()?;
    parse_sink_serial(&String::from_utf8_lossy(&output.stdout))
}

/// The `object.serial` of a `wpctl inspect` listing, which `pw-record
/// --target` accepts.
fn parse_sink_serial(wpctl_output: &str) -> Option<String> {
    wpctl_output
        .lines()
        .find(|line| line.contains("object.serial"))
        .and_then(|line| line.split('"').nth(1))
        .map(str::to_string)
}

/// Records the sink in the microphone's rate and channel count, so the two
/// WAV files can be mixed sample by sample.
fn pw_record_args(serial: &str, path: &Path, sample_rate: u32, channels: u16) -> Vec<OsString> {
    vec![
        "--target".into(),
        serial.into(),
        "--rate".into(),
        sample_rate.to_string().into(),
        "--channels".into(),
        channels.to_string().into(),
        "--format".into(),
        "s16".into(),
        path.as_os_str().to_os_string(),
    ]
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::time::{Duration, Instant};

    use super::*;

    const WPCTL_SINK: &str = "id 61, type PipeWire:Interface:Node\n    alsa.card = \"1\"\n    alsa.card_name = \"sof-hda-dsp\"\n  * object.serial = \"61\"\n    node.name = \"alsa_output.pci\"\n";

    /// Waits up to 5 s for the process to end, and never leaves it running.
    fn signal_that_ended(mut child: Child) -> Option<i32> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().unwrap() {
                return status.signal();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        None
    }

    /// The kernel watches the thread that started the process, so a thread
    /// that ends stands in for martin closing or crashing.
    #[test]
    fn the_recorder_is_told_to_stop_when_its_starter_is_gone() {
        let child = std::thread::spawn(|| recorder("sleep", vec!["60".into()]).spawn().unwrap())
            .join()
            .unwrap();
        assert_eq!(signal_that_ended(child), Some(libc::SIGTERM));
    }

    #[test]
    fn parse_sink_serial_reads_object_serial() {
        assert_eq!(parse_sink_serial(WPCTL_SINK).as_deref(), Some("61"));
    }

    #[test]
    fn parse_sink_serial_returns_none_without_serial() {
        assert_eq!(
            parse_sink_serial("id 61, type PipeWire:Interface:Node\n    alsa.card = \"1\"\n"),
            None
        );
        assert_eq!(parse_sink_serial(""), None);
    }

    #[test]
    fn pw_record_args_target_the_sink_with_the_mic_format() {
        let args = pw_record_args("61", Path::new("/tmp/rec.sys.wav"), 48000, 2);
        let expected: Vec<OsString> = [
            "--target",
            "61",
            "--rate",
            "48000",
            "--channels",
            "2",
            "--format",
            "s16",
            "/tmp/rec.sys.wav",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        assert_eq!(args, expected);
    }
}
