//! Join allowlisted application events to a recording on the same local clock.
//! No raw log lines, host paths or absolute timestamps leave this module.
use chrono::{Datelike, Local, TimeZone};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub(super) fn classify(line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    let action = lower.rsplit("==>").next()?.trim();
    let action = action.split_once(") ").map_or(action, |(_, s)| s);
    let action = action.strip_prefix("lmcrypto writelog:").unwrap_or(action);
    let action = action.trim_end_matches('.');
    let key = match action {
        _ if action.starts_with("readfileformdevice ") => "fileRead",
        _ if action.starts_with("savefiletodevice ") => "fileWrite",
        _ if action.starts_with("updatedevbasestate failed")
            || action.starts_with("updatedevheartstate failed") =>
        {
            "stateError"
        }
        _ if action.starts_with("dev connect changed, state:disconnected") => "disconnected",
        "read version" | "get firmware version" | "read firmware version" => "version",
        "read id" | "read device id" => "identity",
        "read function" | "get capabilities" => "capabilities",
        "open device" | "device connected" | "connect device" => "open",
        "close device" | "close dev" | "disconnect device" => "close",
        "start preview" | "start frame" | "preview started" => "preview",
        "stop preview" | "stop frame" | "preview stopped" => "previewStop",
        "start job" | "job started" | "start mark" | "startmark" => "start",
        "send job" | "upload job" | "download list" | "send list" => "upload",
        "pause job" | "job paused" | "pause mark" => "pause",
        "resume job" | "job resumed" | "resume mark" => "resume",
        "stop job" | "job stopped" | "stop mark" => "stop",
        "job finished" | "job completed" | "mark finished" => "complete",
        "read status" | "get status" | "query status" => "status",
        "auto focus" | "autofocus" | "start focus" => "focus",
        "move axis" | "move to" | "set position" => "position",
        "set power" | "set frequency" | "set pulse width" | "write parameters" => "parameters",
        "select source" | "switch source" | "set laser type" => "source",
        _ if action.starts_with("usbtransfer::opendev::") => "open",
        _ if action.starts_with("usbtransfer::closedev::") => "close",
        _ if action.starts_with("dev init,") => "initialize",
        _ if action.starts_with("read ")
            && lower
                .split('[')
                .skip(1)
                .any(|tail| tail.starts_with("executor]")) =>
        {
            "otherRead"
        }
        _ => return None,
    };
    Some(key)
}

fn collect(root: &Path, first: i64, last: i64) -> Result<(Vec<Value>, bool), String> {
    let Some(date) = Local.timestamp_micros(first).single() else {
        return Err("Invalid recording date".into());
    };
    let stamp = Regex::new(
        r"^\[?(?:(\d{4})[-/])?(\d{2})[-/]?(\d{2})[ T](\d{2}):(\d{2}):(\d{2})[.,](\d{1,6})(Z|[+-]\d\d:\d\d)?(?:\]|\s)",
    )
    .unwrap();
    // Only explicit units in complete setting actions, never arbitrary log text.
    let setting=Regex::new(r"(?i)^(?:\[(?:info|debug|job|settings)\]\s*)?(?:set\s+)?(?:laser[ _-]?)?(power|frequency|freq|pulse[ _-]?(?:width|duration)|pulse)\s*[=: ]\s*([0-9]{1,8}(?:\.[0-9]{1,8})?)\s*(%|khz|hz|ns|us|µs|μs)$").unwrap();
    let mut events = Vec::new();
    let mut limited = false;
    let mut files = Vec::new();
    for folder in [root.to_owned(), root.join("logs"), root.join("log")] {
        if !super::configuration::eligible(&folder, true) {
            continue;
        }
        let Ok(items) = fs::read_dir(&folder) else {
            continue;
        };
        for item in items.flatten().take(1024) {
            let p = item.path();
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or_default();
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            if !(ext.eq_ignore_ascii_case("log")
                || (ext.eq_ignore_ascii_case("txt")
                    && stem.len() == 8
                    && stem.bytes().all(|c| c.is_ascii_digit())))
                || !super::configuration::eligible(&p, false)
            {
                continue;
            }
            if let Ok(m) = item.metadata()
                && let Ok(t) = m.modified()
            {
                files.push((t, p));
            }
        }
    }
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, path) in files.into_iter().take(8) {
        let Ok(mut f) = fs::File::open(path) else {
            continue;
        };
        let len = f.metadata().map(|m| m.len()).unwrap_or_default();
        let offset = len.saturating_sub(512 * 1024);
        if f.seek(SeekFrom::Start(offset)).is_err() {
            continue;
        }
        let mut buf = Vec::new();
        if f.take(512 * 1024).read_to_end(&mut buf).is_err() {
            continue;
        }
        for line in String::from_utf8_lossy(&buf)
            .lines()
            .skip(usize::from(offset > 0))
        {
            if line.len() > 4096 {
                continue;
            }
            let Some(c) = stamp.captures(line) else {
                continue;
            };
            let number = |i: usize| c[i].parse::<u32>().unwrap_or_default();
            let year = c
                .get(1)
                .and_then(|v| v.as_str().parse::<i32>().ok())
                .unwrap_or(date.year());
            let local = Local
                .with_ymd_and_hms(year, number(2), number(3), number(4), number(5), number(6))
                .single();
            let us = if c.get(8).is_some() {
                let raw = c
                    .get(0)
                    .unwrap()
                    .as_str()
                    .trim()
                    .trim_matches(['[', ']'])
                    .replace(' ', "T")
                    .replace(',', ".");
                let Ok(t) = chrono::DateTime::parse_from_rfc3339(&raw) else {
                    continue;
                };
                t.timestamp_micros()
            } else {
                let Some(t) = local else { continue };
                t.timestamp_micros() + i64::from(number(7)) * 10i64.pow(6 - c[7].len() as u32)
            };
            if us < first - 500_000 || us > last + 50_000 {
                continue;
            }
            let body = line[c.get(0).unwrap().end()..].trim();
            let action = body.rsplit("==>").next().unwrap_or("").trim();
            let mut event = json!({"us":us-first,"precisionUs":10i64.pow(6-c[7].len() as u32)});
            if let Some(hit) = setting.captures(action) {
                let Ok(value) = hit[2].parse::<f64>() else {
                    continue;
                };
                let (parameter, unit) = match (
                    hit[1].to_lowercase().replace([' ', '_', '-'], "").as_str(),
                    hit[3].to_lowercase().as_str(),
                ) {
                    ("power", "%") if value <= 100.0 => ("power", "%"),
                    ("frequency" | "freq", "khz") if value > 0.0 => ("frequency", "kHz"),
                    ("frequency" | "freq", "hz") if value > 0.0 => ("frequency", "Hz"),
                    ("pulsewidth" | "pulseduration" | "pulse", "us" | "µs" | "μs") => {
                        ("pulse", "µs")
                    }
                    ("pulsewidth" | "pulseduration" | "pulse", "ns") => ("pulse", "ns"),
                    _ => continue,
                };
                event["label"] = json!("parameters");
                event["setting"] = json!({"parameter":parameter,"unit":unit,"value":value});
            } else if let Some(label) = classify(body) {
                event["label"] = json!(label);
            } else {
                continue;
            }
            if events.len() >= 512 {
                limited = true;
                break;
            }
            events.push(event);
        }
    }
    events.sort_by_key(|x| x["us"].as_i64());
    events.dedup();
    Ok((events, limited))
}

pub fn annotate(trace: &mut Value, root: &Path) {
    let Some(first) = trace.get("localOriginUs").and_then(Value::as_i64) else {
        return;
    };
    let Some(delta) = trace["frames"]
        .as_array()
        .and_then(|v| v.last())
        .and_then(|f| f["us"].as_i64())
    else {
        return;
    };
    if let Ok((events, limited)) = collect(root, first, first + delta) {
        trace["markers"] = Value::Array(events);
        trace["markersLimited"] = json!(limited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offset_and_utc_log_variants() {
        let dir = tempfile::tempdir().unwrap();
        let t = chrono::DateTime::parse_from_rfc3339("2026-04-03T10:00:00Z")
            .unwrap()
            .timestamp_micros();
        fs::write(dir.path().join("other.log"),"2026-04-03T10:00:00.010Z [INFO] laser_power=18%\n2026-04-03T12:00:00.020+02:00 freq: 31kHz\n2026-04-03T10:00:00.030Z PulseWidth = 55 ns\n2026-04-03T10:00:00.040Z power=33").unwrap();
        let (events, _) = collect(dir.path(), t, t + 50000).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0]["us"], 10000);
        assert_eq!(events[1]["us"], 20000);
        assert_eq!(events[2]["setting"]["parameter"], "pulse");
    }
    #[test]
    fn records_only_timed_explicit_settings() {
        let dir = tempfile::tempdir().unwrap();
        let t = Local
            .with_ymd_and_hms(2026, 12, 14, 12, 0, 0)
            .single()
            .unwrap()
            .timestamp_micros();
        fs::write(dir.path().join("sample.log"),"1214 12:00:00.010 ==> set power=23%\n1214 12:00:00.012 set frequency 45 kHz\n1214 12:00:00.013 set pulse duration: 1.2 us\n1214 12:00:00.014 set power=333%\n1214 12:00:00.015 set power=33% SECRET\n1214 12:00:00.016 set frequency 5").unwrap();
        let (events, limited) = collect(dir.path(), t, t + 50000).unwrap();
        assert!(!limited);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0]["setting"]["value"], 23.0);
        assert_eq!(events[1]["setting"]["unit"], "kHz");
        assert_eq!(events[2]["setting"]["unit"], "µs");
    }
    #[test]
    fn app_events_filter_clock_labels_and_private_text() {
        let dir = tempfile::tempdir().unwrap();
        let t = Local
            .with_ymd_and_hms(2026, 12, 14, 12, 0, 0)
            .single()
            .unwrap()
            .timestamp_micros();
        fs::write(dir.path().join("20261214.txt"),"1214 12:00:00.010001 [I] [executor] ==> LmCrypto writeLog:read VERSION\n1214 12:00:00.000009 [I] [transfer] ==> UsbTransfer::OpenDev:: SECRET\n1214 11:59:51.000000 [I] ==> resume job\n2026-12-14 12:00:01.002 start preview\n1214 12:00:00.023 application SECRET\n").unwrap();
        let mut v = json!({"localOriginUs":t,"frames":[{"us":2000000}]});
        annotate(&mut v, dir.path());
        assert_eq!(v["markers"].as_array().unwrap().len(), 3);
        assert_eq!(v["markers"][0]["label"], "open");
        assert_eq!(v["markers"][1]["us"], 10001);
        assert_eq!(v["markers"][2]["precisionUs"], 1000);
        assert!(!v.to_string().contains("SECRET"));
    }
}
