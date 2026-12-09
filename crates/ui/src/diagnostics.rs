use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

use crate::config::AppConfig;

/// Reads combined RAM + Swap usage percentage (0.0..=100.0) from `/proc/meminfo`.
pub fn read_ram_plus_swap_percent() -> Option<f32> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let mut mem_total_kb = 0u64;
    let mut mem_avail_kb = 0u64;
    let mut swap_total_kb = 0u64;
    let mut swap_free_kb = 0u64;

    for line in meminfo.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let Some(val_str) = parts.next() else { continue };
        let Ok(val) = val_str.parse::<u64>() else {
            continue;
        };
        match key {
            "MemTotal:" => mem_total_kb = val,
            "MemAvailable:" => mem_avail_kb = val,
            "SwapTotal:" => swap_total_kb = val,
            "SwapFree:" => swap_free_kb = val,
            _ => {}
        }
    }

    let total = mem_total_kb + swap_total_kb;
    if total == 0 {
        return None;
    }
    let used = (mem_total_kb.saturating_sub(mem_avail_kb))
        + (swap_total_kb.saturating_sub(swap_free_kb));
    Some(((used as f64 / total as f64) * 100.0) as f32)
}

/// Sends a native Wayland/Linux desktop notification via `org.freedesktop.Notifications` over D-Bus.
pub async fn send_desktop_notification(summary: &str, body: &str) {
    let Ok(conn) = zbus::Connection::session().await else {
        return;
    };
    let Ok(proxy) = zbus::Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await
    else {
        return;
    };
    let hints: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    let actions: Vec<&str> = Vec::new();
    let _ = proxy
        .call::<_, _, u32>(
            "Notify",
            &(
                "Studio Effects",
                0u32,
                "preferences-system",
                summary,
                body,
                actions,
                hints,
                5000i32,
            ),
        )
        .await;
}


static PRIVACY_NOTIF_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static LAST_PRIVACY_BITS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Notifies the Desktop Environment via `org.freedesktop.Notifications` when Studio Effects
/// is actively using the camera and/or microphone, and clears the indicator when released.
pub async fn sync_hardware_privacy_indicator(camera_active: bool, mic_active: bool) {
    use std::sync::atomic::Ordering;
    let bits = (camera_active as u8) | ((mic_active as u8) << 1);
    let prev = LAST_PRIVACY_BITS.swap(bits, Ordering::SeqCst);
    if prev == bits {
        return;
    }

    let Ok(conn) = zbus::Connection::session().await else {
        return;
    };
    let Ok(proxy) = zbus::Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await
    else {
        return;
    };

    let current_id = PRIVACY_NOTIF_ID.load(Ordering::SeqCst);
    if bits == 0 {
        if current_id != 0 {
            let _ = proxy.call::<_, _, ()>("CloseNotification", &(current_id,)).await;
            PRIVACY_NOTIF_ID.store(0, Ordering::SeqCst);
        }
        return;
    }

    let (icon, body) = match (camera_active, mic_active) {
        (true, true) => ("camera-video", "Studio Effects is using your Camera and Microphone"),
        (true, false) => ("camera-video", "Studio Effects is using your Camera"),
        (false, true) => ("audio-input-microphone", "Studio Effects is using your Microphone"),
        (false, false) => unreachable!(),
    };

    let mut hints: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    hints.insert("category", zbus::zvariant::Value::from("device"));
    hints.insert("resident", zbus::zvariant::Value::from(true));
    hints.insert("transient", zbus::zvariant::Value::from(true));
    let actions: Vec<&str> = Vec::new();

    if let Ok(new_id) = proxy
        .call::<_, _, u32>(
            "Notify",
            &(
                "Studio Effects",
                current_id,
                icon,
                "Studio Effects Active",
                body,
                actions,
                hints,
                0i32,
            ),
        )
        .await
    {
        PRIVACY_NOTIF_ID.store(new_id, Ordering::SeqCst);
    }
}

/// Collects hardware info, available sensors (`/sys/class/hwmon`, `/sys/class/video4linux`, `/proc/asound`),
/// benchmarked capabilities, and debug logs into a `.zip` file, then opens a `mailto:` link.
pub fn build_issue_report_zip(config: &AppConfig, debug_logs: &[String]) -> std::io::Result<PathBuf> {
    let out_dir = dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("studio-effects-ui");
    std::fs::create_dir_all(&out_dir)?;
    let zip_path = out_dir.join("studio-effects-issue-report.zip");

    let file = std::fs::File::create(&zip_path)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    // 1. Hardware info
    let mut hw = String::new();
    if let Ok(cpuinfo) = std::fs::read_to_string("/proc/cpuinfo") {
        hw.push_str("=== /proc/cpuinfo ===\n");
        hw.push_str(&cpuinfo);
        hw.push('\n');
    }
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        hw.push_str("=== /proc/meminfo ===\n");
        hw.push_str(&meminfo);
        hw.push('\n');
    }
    zip.start_file("hardware_info.txt", options)?;
    zip.write_all(hw.as_bytes())?;

    // 2. Sensors & media devices (hwmon, video4linux, asound)
    let mut sensors = String::new();
    for (label, dir) in [
        ("hwmon", "/sys/class/hwmon"),
        ("video4linux", "/sys/class/video4linux"),
        ("drm", "/sys/class/drm"),
    ] {
        sensors.push_str(&format!("=== {label} ===\n"));
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name_file = entry.path().join("name");
                let dev_name = std::fs::read_to_string(name_file)
                    .unwrap_or_else(|_| entry.file_name().to_string_lossy().into_owned());
                sensors.push_str(&format!("{}: {}\n", entry.path().display(), dev_name.trim()));
            }
        }
    }
    if let Ok(cards) = std::fs::read_to_string("/proc/asound/cards") {
        sensors.push_str("=== /proc/asound/cards ===\n");
        sensors.push_str(&cards);
    }
    zip.start_file("sensors_and_devices.txt", options)?;
    zip.write_all(sensors.as_bytes())?;

    // 3. Benchmarked capabilities & config
    let bench_toml = toml::to_string_pretty(config).unwrap_or_default();
    zip.start_file("benchmark_report.toml", options)?;
    zip.write_all(bench_toml.as_bytes())?;

    // 4. Debug logs
    zip.start_file("debug_logs.txt", options)?;
    zip.write_all(debug_logs.join("\n").as_bytes())?;

    zip.finish()?;
    Ok(zip_path)
}

pub fn open_mailto_with_report(zip_path: &std::path::Path) {
    let path_str = zip_path.display().to_string();
    let subject = url_encode("Linux Studio Effects - Issue Report");
    let body = url_encode(&format!(
        "Please find the attached hardware, sensor, and benchmark report.\nReport archive path: {path_str}\n\nDescribe the issue below:\n"
    ));
    let attach = url_encode(&path_str);
    let mailto = format!("mailto:?subject={subject}&body={body}&attach={attach}");
    let _ = std::process::Command::new("xdg-open").arg(mailto).spawn();
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            b'\n' => out.push_str("%0A"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
