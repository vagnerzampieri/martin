//! System audio on Linux: `pw-record` recording the default PipeWire sink.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// A running `pw-record` process writing the system audio WAV.
pub struct SystemAudio(Child);

impl SystemAudio {
    /// Starts capturing into `path`. `None` when PipeWire, `wpctl`,
    /// `pw-record` or a default sink is missing; the recording continues
    /// mic-only.
    pub fn start(path: &Path, sample_rate: u32, channels: u16) -> Option<SystemAudio> {
        let serial = default_sink_serial()?;
        Command::new("pw-record")
            .args(pw_record_args(&serial, path, sample_rate, channels))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .map(SystemAudio)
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
                eprintln!("Warning: pw-record exited with status: {}", status);
            }
            Err(e) => {
                eprintln!("Warning: failed to wait for pw-record: {}", e);
            }
            _ => {}
        }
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
    use super::*;

    const WPCTL_SINK: &str = "id 61, type PipeWire:Interface:Node\n    alsa.card = \"1\"\n    alsa.card_name = \"sof-hda-dsp\"\n  * object.serial = \"61\"\n    node.name = \"alsa_output.pci\"\n";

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
