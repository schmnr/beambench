//! Opt-in, zero-privilege, auto-redacting protocol capture CLI subcommands.

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use beambench_service::ops::protocol_capture::{
    CaptureMode, CaptureSession, ProtocolCaptureConfig, redact_capture_file,
};
use clap::Subcommand;

#[derive(Subcommand)]
pub enum CaptureCmd {
    /// Proxy loopback TCP traffic to a target controller and save a redacted ZIP bundle
    Tcp {
        /// Upstream controller host:port (e.g. 192.168.1.50:8080)
        #[arg(long)]
        target: String,
        /// Optional local port on 127.0.0.1 (defaults to an ephemeral port)
        #[arg(long)]
        listen_port: Option<u16>,
        /// Output path for the redacted ZIP bundle
        #[arg(short, long)]
        output: PathBuf,
        /// Stop automatically after this many seconds
        #[arg(long)]
        max_seconds: Option<u64>,
        /// Maximum captured bytes before truncating (capped at 16 MiB)
        #[arg(long)]
        max_bytes: Option<usize>,
    },
    /// Proxy loopback UDP traffic to a target controller and save a redacted ZIP bundle
    Udp {
        /// Upstream controller host:port (e.g. 192.168.1.50:50200)
        #[arg(long)]
        target: String,
        /// Optional local port on 127.0.0.1 (defaults to an ephemeral port)
        #[arg(long)]
        listen_port: Option<u16>,
        /// Output path for the redacted ZIP bundle
        #[arg(short, long)]
        output: PathBuf,
        /// Stop automatically after this many seconds
        #[arg(long)]
        max_seconds: Option<u64>,
        /// Maximum captured bytes before truncating (capped at 16 MiB)
        #[arg(long)]
        max_bytes: Option<usize>,
    },
    /// Bridge a serial port to a local loopback TCP socket and save a redacted ZIP bundle
    Serial {
        /// Serial port path (e.g. /dev/cu.usbserial-10 or COM3)
        #[arg(long)]
        port: String,
        /// Serial baud rate
        #[arg(long, default_value_t = 115_200)]
        baud: u32,
        /// Optional local port on 127.0.0.1 (defaults to an ephemeral port)
        #[arg(long)]
        listen_port: Option<u16>,
        /// Output path for the redacted ZIP bundle
        #[arg(short, long)]
        output: PathBuf,
        /// Stop automatically after this many seconds
        #[arg(long)]
        max_seconds: Option<u64>,
        /// Maximum captured bytes before truncating (capped at 16 MiB)
        #[arg(long)]
        max_bytes: Option<usize>,
    },
    /// Offline-redact an existing text or JSONL capture log
    Redact {
        /// Input text or JSONL log path
        input: PathBuf,
        /// Output path for the redacted file
        output: PathBuf,
    },
}

pub fn handle_capture(cmd: CaptureCmd, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    match cmd {
        CaptureCmd::Tcp {
            target,
            listen_port,
            output,
            max_seconds,
            max_bytes,
        } => {
            let (target_host, target_port) = parse_host_port(&target)?;
            run_live_capture(
                ProtocolCaptureConfig {
                    mode: CaptureMode::TcpProxy {
                        target_host,
                        target_port,
                        listen_port,
                    },
                    output_path: Some(output),
                    max_bytes,
                    label: None,
                },
                max_seconds,
                json,
            )
        }
        CaptureCmd::Udp {
            target,
            listen_port,
            output,
            max_seconds,
            max_bytes,
        } => {
            let (target_host, target_port) = parse_host_port(&target)?;
            run_live_capture(
                ProtocolCaptureConfig {
                    mode: CaptureMode::UdpProxy {
                        target_host,
                        target_port,
                        listen_port,
                    },
                    output_path: Some(output),
                    max_bytes,
                    label: None,
                },
                max_seconds,
                json,
            )
        }
        CaptureCmd::Serial {
            port,
            baud,
            listen_port,
            output,
            max_seconds,
            max_bytes,
        } => run_live_capture(
            ProtocolCaptureConfig {
                mode: CaptureMode::SerialBridge {
                    port,
                    baud_rate: baud,
                    listen_port,
                },
                output_path: Some(output),
                max_bytes,
                label: None,
            },
            max_seconds,
            json,
        ),
        CaptureCmd::Redact { input, output } => {
            let summary = redact_capture_file(&input, &output)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!(
                    "Redacted {} lines ({} sensitive items scrubbed) -> {}",
                    summary.lines_processed, summary.redacted_items_count, summary.output_path
                );
            }
            Ok(())
        }
    }
}

fn parse_host_port(target: &str) -> Result<(String, u16), Box<dyn std::error::Error>> {
    let trimmed = target.trim();
    let (host, port_str) = if let Some(rest) = trimmed.strip_prefix('[') {
        let (h, p) = rest
            .split_once("]:")
            .ok_or_else(|| format!("Invalid target `{target}`; expected [host]:port"))?;
        (h, p)
    } else {
        trimmed
            .rsplit_once(':')
            .ok_or_else(|| format!("Invalid target `{target}`; expected host:port"))?
    };

    if host.trim().is_empty() {
        return Err(format!("Invalid target `{target}`; host cannot be empty").into());
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| format!("Invalid port in target `{target}`"))?;
    if port == 0 {
        return Err(format!("Invalid port 0 in target `{target}`").into());
    }
    Ok((host.trim().to_owned(), port))
}

fn run_live_capture(
    config: ProtocolCaptureConfig,
    max_seconds: Option<u64>,
    json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let session = CaptureSession::start(config)?;
    let status = session.status();
    let listen_addr = status.listen_addr.as_deref().unwrap_or("127.0.0.1");

    if json {
        eprintln!("Protocol capture listening on {listen_addr} (loopback only, auto-redacting).");
        let _ = io::stderr().flush();
    } else {
        println!("Protocol capture listening on {listen_addr} (loopback only, auto-redacting).");
        if let Some(secs) = max_seconds {
            println!("Stopping automatically after {secs}s, or press Ctrl+C to stop early.");
        } else {
            println!("Press Ctrl+C (or close stdin) to stop and save the redacted ZIP bundle.");
        }
        let _ = io::stdout().flush();
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(wait_for_capture_stop(max_seconds))?;

    let result = session.stop()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        println!(
            "Saved redacted capture bundle to {} ({} frames, {} bytes, {} connections, {} redacted items{})",
            result.output_path,
            result.frames_captured,
            result.bytes_captured,
            result.connections,
            result.redacted_items_count,
            if result.truncated { ", truncated" } else { "" },
        );
    }
    Ok(())
}

async fn wait_for_capture_stop(max_seconds: Option<u64>) -> io::Result<()> {
    if let Some(secs) = max_seconds {
        tokio::select! {
            sig = crate::host::shutdown_signal() => sig,
            _ = tokio::time::sleep(Duration::from_secs(secs)) => Ok(()),
        }
    } else {
        let (eof_tx, eof_rx) = tokio::sync::oneshot::channel::<()>();
        std::thread::Builder::new()
            .name("bb-capture-stdin-eof".to_owned())
            .spawn(move || {
                let mut stdin = io::stdin();
                let mut buf = [0u8; 64];
                loop {
                    match stdin.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            let _ = eof_tx.send(());
                            break;
                        }
                        Ok(_) => {}
                    }
                }
            })?;

        tokio::select! {
            sig = crate::host::shutdown_signal() => sig,
            _ = eof_rx => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cli, Commands};
    use clap::Parser;

    #[test]
    fn parses_capture_subcommands() {
        let tcp = Cli::try_parse_from([
            "beambench",
            "capture",
            "tcp",
            "--target",
            "192.168.1.50:8080",
            "--listen-port",
            "9090",
            "--output",
            "/tmp/out.zip",
            "--max-seconds",
            "30",
        ])
        .unwrap();
        assert!(matches!(
            tcp.command,
            Commands::Capture {
                command: CaptureCmd::Tcp {
                    listen_port: Some(9090),
                    max_seconds: Some(30),
                    ..
                }
            }
        ));

        let udp = Cli::try_parse_from([
            "beambench",
            "capture",
            "udp",
            "--target",
            "192.168.1.50:50200",
            "--output",
            "/tmp/udp.zip",
        ])
        .unwrap();
        assert!(matches!(
            udp.command,
            Commands::Capture {
                command: CaptureCmd::Udp { .. }
            }
        ));

        let serial = Cli::try_parse_from([
            "beambench",
            "capture",
            "serial",
            "--port",
            "/dev/cu.usbserial-10",
            "--baud",
            "115200",
            "--output",
            "/tmp/serial.zip",
        ])
        .unwrap();
        assert!(matches!(
            serial.command,
            Commands::Capture {
                command: CaptureCmd::Serial { baud: 115_200, .. }
            }
        ));

        let redact =
            Cli::try_parse_from(["beambench", "capture", "redact", "in.jsonl", "out.jsonl"])
                .unwrap();
        assert!(matches!(
            redact.command,
            Commands::Capture {
                command: CaptureCmd::Redact { .. }
            }
        ));
    }

    #[test]
    fn parse_host_port_handles_ipv4_hostname_and_ipv6() {
        assert_eq!(
            parse_host_port("192.168.1.50:8080").unwrap(),
            ("192.168.1.50".to_owned(), 8080)
        );
        assert_eq!(
            parse_host_port("controller.local:50200").unwrap(),
            ("controller.local".to_owned(), 50200)
        );
        assert_eq!(
            parse_host_port("[::1]:8080").unwrap(),
            ("::1".to_owned(), 8080)
        );
        assert!(parse_host_port("missing-port").is_err());
        assert!(parse_host_port("127.0.0.1:0").is_err());
        assert!(parse_host_port(":8080").is_err());
    }

    #[test]
    fn handle_capture_redact_scrubs_file() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.log");
        let output = dir.path().join("out.log");
        std::fs::write(
            &input,
            "{\"sessionToken\":\"super_secret_token_999\"}\nG1X90Y94S10F1200\n",
        )
        .unwrap();

        handle_capture(
            CaptureCmd::Redact {
                input,
                output: output.clone(),
            },
            true,
        )
        .unwrap();

        let text = std::fs::read_to_string(output).unwrap();
        assert!(!text.contains("super_secret_token_999"));
        assert!(text.contains("G1X90Y94S10F1200"));
    }
}
