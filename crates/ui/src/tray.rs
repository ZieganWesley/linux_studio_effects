use std::path::PathBuf;

use ksni::{Handle, Icon, ToolTip, TrayMethods};
use tokio::sync::broadcast::Sender;

const ACTIVE_ICON_NAME: &str = "studio-effects-active";
const IDLE_ICON_NAME: &str = "studio-effects-idle";

pub const APP_ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24">
  <circle cx="12" cy="12" r="9.2" fill="none" stroke="currentColor" stroke-width="1.7"/>
  <rect x="7.65" y="9.1" width="1.7" height="5.8" rx="0.85" fill="currentColor"/>
  <rect x="11.15" y="6.8" width="1.7" height="10.4" rx="0.85" fill="currentColor"/>
  <rect x="14.65" y="9.1" width="1.7" height="5.8" rx="0.85" fill="currentColor"/>
</svg>
"##;

const ACTIVE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24">
  <circle cx="12" cy="12" r="9.2" fill="none" stroke="#F2F2F7" stroke-width="1.7"/>
  <rect x="7.65" y="9.1" width="1.7" height="5.8" rx="0.85" fill="#F2F2F7"/>
  <rect x="11.15" y="6.8" width="1.7" height="10.4" rx="0.85" fill="#F2F2F7"/>
  <rect x="14.65" y="9.1" width="1.7" height="5.8" rx="0.85" fill="#F2F2F7"/>
</svg>
"##;

const IDLE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24">
  <g opacity="0.48">
    <circle cx="12" cy="12" r="9.2" fill="none" stroke="#D8D8E0" stroke-width="1.7"/>
    <rect x="7.65" y="9.1" width="1.7" height="5.8" rx="0.85" fill="#D8D8E0"/>
    <rect x="11.15" y="6.8" width="1.7" height="10.4" rx="0.85" fill="#D8D8E0"/>
    <rect x="14.65" y="9.1" width="1.7" height="5.8" rx="0.85" fill="#D8D8E0"/>
  </g>
</svg>
"##;

#[derive(Debug, Clone)]
pub enum TrayCommand {
    OpenOrToggle,
    ToggleMaster,
    Quit,
}

#[derive(Debug, Clone)]
pub struct TrayStatus {
    pub any_active: bool,
    pub master_enabled: bool,
    pub summary: String,
}

impl Default for TrayStatus {
    fn default() -> Self {
        Self {
            any_active: false,
            master_enabled: true,
            summary: "No active studio effects".to_string(),
        }
    }
}

pub struct StudioTray {
    tx: Sender<TrayCommand>,
    icon_dir: Option<String>,
    pub status: TrayStatus,
}

impl ksni::Tray for StudioTray {
    fn id(&self) -> String {
        "studio-effects-ui".to_string()
    }

    fn title(&self) -> String {
        "Studio Effects".to_string()
    }

    fn icon_name(&self) -> String {
        if self.icon_dir.is_some() {
            if self.status.any_active {
                ACTIVE_ICON_NAME.to_string()
            } else {
                IDLE_ICON_NAME.to_string()
            }
        } else {
            String::new()
        }
    }

    fn icon_theme_path(&self) -> String {
        self.icon_dir.clone().unwrap_or_default()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![
            render_tray_icon_sized(self.status.any_active, 22),
            render_tray_icon_sized(self.status.any_active, 32),
            render_tray_icon_sized(self.status.any_active, 48),
            render_tray_icon_sized(self.status.any_active, 64),
        ]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "Studio Effects".to_string(),
            description: self.status.summary.clone(),
            icon_name: self.icon_name(),
            icon_pixmap: Vec::new(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(TrayCommand::OpenOrToggle);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        vec![
            StandardItem {
                label: "Open Studio Effects".to_string(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::OpenOrToggle);
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Enable Studio Effects".to_string(),
                checked: self.status.master_enabled,
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::ToggleMaster);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".to_string(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Writes vector SVG tray icons into a runtime directory for crisp HiDPI rendering via `icon_theme_path`.
fn ensure_tray_svg_theme_dir() -> Option<String> {
    let base: PathBuf = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let icon_dir = base.join("studio-effects-tray-icons");
    std::fs::create_dir_all(&icon_dir).ok()?;
    std::fs::write(
        icon_dir.join(format!("{ACTIVE_ICON_NAME}.svg")),
        ACTIVE_SVG.as_bytes(),
    )
    .ok()?;
    std::fs::write(
        icon_dir.join(format!("{IDLE_ICON_NAME}.svg")),
        IDLE_SVG.as_bytes(),
    )
    .ok()?;
    Some(icon_dir.to_string_lossy().into_owned())
}

/// Signed distance to a vertical capsule centered at `(cx, 12.0)` with half-height `hh` and radius `r`.
#[inline]
fn sd_vertical_capsule(px: f32, py: f32, cx: f32, half_span: f32, radius: f32) -> f32 {
    let dx = px - cx;
    let dy = (py - 12.0).abs() - half_span;
    let clamped_dy = dy.max(0.0);
    (dx * dx + clamped_dy * clamped_dy).sqrt() - radius
}


/// Generates an SDF anti-aliased **RGBA8** application/taskbar icon adapted to dark/light themes.
pub fn render_app_icon_rgba(size: usize, dark_theme: bool) -> Vec<u8> {
    let mut data = Vec::with_capacity(size * size * 4);
    let (r, g, b): (u8, u8, u8) = if dark_theme { (242, 242, 247) } else { (30, 30, 36) };
    let scale = size as f32 / 24.0;

    for y in 0..size {
        for x in 0..size {
            let px = (x as f32 + 0.5) / scale;
            let py = (y as f32 + 0.5) / scale;

            let dx = px - 12.0;
            let dy = py - 12.0;
            let dist_center = (dx * dx + dy * dy).sqrt();

            let d_ring = (dist_center - 9.2).abs() - 0.85;
            let d_center_bar = sd_vertical_capsule(px, py, 12.0, 4.35, 0.85);
            let d_left_bar = sd_vertical_capsule(px, py, 8.5, 2.05, 0.85);
            let d_right_bar = sd_vertical_capsule(px, py, 15.5, 2.05, 0.85);

            let d_vec = d_ring.min(d_center_bar).min(d_left_bar).min(d_right_bar);
            let coverage = (0.5 - d_vec * scale).clamp(0.0, 1.0);
            let alpha = (coverage * 255.0).round() as u8;

            if alpha > 0 {
                data.extend_from_slice(&[r, g, b, alpha]);
            } else {
                data.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    data
}

/// Generates a crisp, anti-aliased **monochrome** ARGB32 tray icon at the default 48x48 size.
pub fn render_tray_icon(active: bool) -> Icon {
    render_tray_icon_sized(active, 48)
}

/// Generates a crisp, SDF anti-aliased **monochrome** ARGB32 tray icon at the requested pixel size:
/// - Active: crisp bright monochrome (`#F2F2F7`, alpha 255)
/// - Inactive/Suspended/Disabled: faded monochrome (`#D8D8E0`, alpha 122)
pub fn render_tray_icon_sized(active: bool, size: usize) -> Icon {
    let mut data = Vec::with_capacity(size * size * 4);
    let base_alpha: f32 = if active { 255.0 } else { 122.0 };
    let v: u8 = if active { 242 } else { 216 };
    let scale = size as f32 / 24.0;

    for y in 0..size {
        for x in 0..size {
            // Map pixel center to 24x24 vector coordinate space
            let px = (x as f32 + 0.5) / scale;
            let py = (y as f32 + 0.5) / scale;

            let dx = px - 12.0;
            let dy = py - 12.0;
            let dist_center = (dx * dx + dy * dy).sqrt();

            // Outer aperture ring (r=9.2, half-stroke=0.85)
            let d_ring = (dist_center - 9.2).abs() - 0.85;
            // Inner 3-bar monochrome audio waveform with rounded caps
            let d_center_bar = sd_vertical_capsule(px, py, 12.0, 4.35, 0.85);
            let d_left_bar = sd_vertical_capsule(px, py, 8.5, 2.05, 0.85);
            let d_right_bar = sd_vertical_capsule(px, py, 15.5, 2.05, 0.85);

            let d_vec = d_ring.min(d_center_bar).min(d_left_bar).min(d_right_bar);
            let d_px = d_vec * scale;
            let coverage = (0.5 - d_px).clamp(0.0, 1.0);
            let alpha = (coverage * base_alpha).round() as u8;

            if alpha > 0 {
                // ARGB32 network byte order for ksni
                data.extend_from_slice(&[alpha, v, v, v]);
            } else {
                data.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }

    Icon {
        width: size as i32,
        height: size as i32,
        data,
    }
}

/// Spawns the `ksni` StatusNotifierItem service on a dedicated background Tokio thread.
pub fn spawn_tray_service(
    tx: Sender<TrayCommand>,
    initial_active: bool,
) -> Option<Handle<StudioTray>> {
    let icon_dir = ensure_tray_svg_theme_dir();
    let tray = StudioTray {
        tx,
        icon_dir,
        status: TrayStatus {
            any_active: initial_active,
            master_enabled: true,
            summary: if initial_active {
                "Studio effects active".to_string()
            } else {
                "No active studio effects".to_string()
            },
        },
    };

    let (handle_tx, handle_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("studio-tray".to_string())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                let _ = handle_tx.send(None);
                return;
            };
            rt.block_on(async move {
                let handle = tray.spawn().await.ok();
                let ok = handle.is_some();
                let _ = handle_tx.send(handle);
                if ok {
                    std::future::pending::<()>().await;
                }
            });
        })
        .ok()?;

    handle_rx.recv().ok().flatten()
}
