use std::collections::HashSet;

use iced::widget::canvas::{self, Canvas, Geometry};
use iced::widget::{button, column, container, pick_list, row, scrollable, text, toggler};
use iced::{Alignment, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::backend::{BackendDevice, ComputeBackend};
use crate::models::{specs_for_class, HardwareClass};
use crate::state::{Message, StudioState};
use crate::views::style;

pub fn view(state: &StudioState) -> Element<'_, Message> {
    let settings = &state.settings;
    let p = &settings.pressure;

    let studio_hardware_card = container(
        column![
            row![
                text("Studio Hardware (Camera & Mic Routing)")
                    .size(15)
                    .width(Length::Fill),
                button("Refresh")
                    .padding([4, 10])
                    .style(style::de_button_secondary)
                    .on_press(Message::RefreshHardwareEndpoints),
            ]
            .align_y(Alignment::Center),
            row![
                text("Input Camera").size(13).width(Length::Fill),
                pick_list(
                    settings.endpoints.input_cameras.as_slice(),
                    Some(settings.input_camera.clone()),
                    Message::SelectInputCamera,
                )
                .style(style::de_pick_list)
                .width(Length::Fixed(230.0)),
            ]
            .align_y(Alignment::Center),
            row![
                text("Studio Camera (Virtual)").size(13).width(Length::Fill),
                pick_list(
                    settings.endpoints.studio_cameras.as_slice(),
                    Some(settings.studio_camera.clone()),
                    Message::SelectStudioCamera,
                )
                .style(style::de_pick_list)
                .width(Length::Fixed(230.0)),
            ]
            .align_y(Alignment::Center),
            row![
                text("Input Mic").size(13).width(Length::Fill),
                pick_list(
                    settings.endpoints.input_mics.as_slice(),
                    Some(settings.input_mic.clone()),
                    Message::SelectInputMic,
                )
                .style(style::de_pick_list)
                .width(Length::Fixed(230.0)),
            ]
            .align_y(Alignment::Center),
            row![
                text("Studio Mic (Virtual)").size(13).width(Length::Fill),
                pick_list(
                    settings.endpoints.studio_mics.as_slice(),
                    Some(settings.studio_mic.clone()),
                    Message::SelectStudioMic,
                )
                .style(style::de_pick_list)
                .width(Length::Fixed(230.0)),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    )
    .style(style::card_style)
    .padding(14)
    .width(Length::Fill);

    let hardware_class_card = hardware_scale_card(state);

    let backends_card = container(
        column![
            text("Compute Backends (Tree Selection)").size(15),
            text(format!("Video: {}", settings.video_device)).size(12),
            backend_tree(
                state,
                &settings.video_device,
                &settings.video_expanded,
                true,
            ),
            text(format!("Audio: {}", settings.audio_device)).size(12),
            backend_tree(
                state,
                &settings.audio_device,
                &settings.audio_expanded,
                false,
            ),
        ]
        .spacing(8),
    )
    .style(style::card_style)
    .padding(14)
    .width(Length::Fill);

    let utilization_card = container(
        column![
            text("Backend Utilization").size(15),
            util_row("CPU", p.cpu_percent),
            util_row("GPU", p.gpu_percent),
            util_row("NPU", p.npu_percent),
            util_row(
                &format!("RAM + Swap ({:.1} MB app)", p.memory_mb),
                p.memory_swap_percent
            ),
        ]
        .spacing(8),
    )
    .style(style::card_style)
    .padding(14)
    .width(Length::Fill);

    let mut action_row = row![
        button("Re-run Hardware Benchmark")
            .padding([8, 12])
            .style(style::de_button_secondary)
            .on_press(Message::RerunBenchmark),
        button("Report Issue")
            .padding([8, 12])
            .style(style::de_button_secondary)
            .on_press(Message::ReportIssue),
    ]
    .spacing(10);

    if state.model_status.has_missing() {
        let label = if state.downloading_models {
            "Downloading Models...".to_string()
        } else {
            format!(
                "Download Missing Models (~{} MB)",
                state.model_status.missing_size_mb
            )
        };
        let mut dl_btn = button(text(label))
            .padding([8, 12])
            .style(style::de_button_primary);
        if !state.downloading_models {
            dl_btn = dl_btn.on_press(Message::DownloadModels);
        }
        action_row = action_row.push(dl_btn);
    }

    let mut lifecycle_col = column![
        text("System & Lifecycle").size(15),
        action_row,
        row![
            text("Respect system boundaries (auto-suspend >3s overload)")
                .size(13)
                .width(Length::Fill),
            toggler(settings.respect_system_boundaries)
                .on_toggle(Message::ToggleRespectBoundaries),
        ]
        .align_y(Alignment::Center),
        row![
            text("Run in background after closing")
                .size(13)
                .width(Length::Fill),
            toggler(settings.run_in_background).on_toggle(Message::ToggleRunInBackground),
        ]
        .align_y(Alignment::Center),
        row![
            text("Autostart application").size(13).width(Length::Fill),
            toggler(settings.autostart).on_toggle(Message::ToggleAutostart),
        ]
        .align_y(Alignment::Center),
        row![
            text("Debug Logs").size(13).width(Length::Fill),
            toggler(settings.debug_logs_enabled).on_toggle(Message::ToggleDebugLogs),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(12);

    if let Some(status) = &settings.issue_report_status {
        lifecycle_col = lifecycle_col.push(text(status).size(12));
    }

    let mut content = column![
        studio_hardware_card,
        hardware_class_card,
        backends_card,
        utilization_card,
        container(lifecycle_col)
            .style(style::card_style)
            .padding(14)
            .width(Length::Fill),
    ]
    .spacing(12)
    .padding([12, 16]);

    if settings.debug_logs_enabled {
        let mut logs_col = column![].spacing(4);
        for line in state.debug_logs.iter().rev().take(40) {
            logs_col = logs_col.push(text(line).size(11));
        }
        content = content.push(
            container(
                column![
                    row![
                        text(format!("Debug Output ({} entries)", state.debug_logs.len()))
                            .size(12)
                            .width(Length::Fill),
                        button("Clear")
                            .padding([3, 8])
                            .style(style::de_button_secondary)
                            .on_press(Message::ClearDebugLogs),
                    ]
                    .align_y(Alignment::Center),
                    scrollable(logs_col).height(Length::Fixed(110.0)),
                ]
                .spacing(6),
            )
            .style(style::media_surface_style)
            .padding(10)
            .width(Length::Fill),
        );
    }

    scrollable(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn hardware_scale_card(state: &StudioState) -> Element<'_, Message> {
    let selected = state.settings.hardware_class;

    let class_btn = |class: HardwareClass| -> Element<'_, Message> {
        let active = class == selected;
        let btn = button(text(class.label()).size(12))
            .padding([6, 10])
            .on_press(Message::SelectHardwareClass(class));
        if active {
            btn.style(style::de_button_primary).into()
        } else {
            btn.style(style::de_button_secondary).into()
        }
    };

    let tier_row_1 = row![
        class_btn(HardwareClass::Sbc),
        class_btn(HardwareClass::SbcWithGpu),
        class_btn(HardwareClass::Laptop),
    ]
    .spacing(6);

    let tier_row_2 = row![
        class_btn(HardwareClass::LaptopWithModernIgpuNpu),
        class_btn(HardwareClass::LaptopWithDedicatedGpu),
    ]
    .spacing(6);

    let tier_row_3 = row![
        class_btn(HardwareClass::DesktopWithIgpuNpu),
        class_btn(HardwareClass::DesktopWithDgpuNpu),
    ]
    .spacing(6);

    let specs = specs_for_class(selected);
    let mut models_col = column![].spacing(6);
    for spec in specs {
        let is_installed = spec.file_name == "built-in"
            || state
                .model_status
                .models
                .iter()
                .find(|m| m.feature_name.starts_with(spec.feature))
                .map(|m| m.present)
                .unwrap_or(false);

        let status_label = if spec.file_name == "built-in" {
            "Built-in"
        } else if is_installed {
            "Installed"
        } else {
            "Fallback"
        };

        let size_label = if spec.size_mb == 0 {
            "0 MB".to_string()
        } else {
            format!("~{} MB", spec.size_mb)
        };

        models_col = models_col.push(
            container(
                column![
                    row![
                        text(format!("{}: {}", spec.feature, spec.model_name))
                            .size(12)
                            .width(Length::Fill),
                        text(format!(
                            "{} • {} • {} • {}",
                            spec.runtime, size_label, spec.target_perf, status_label
                        ))
                        .size(11),
                    ]
                    .align_y(Alignment::Center),
                    text(format!("File: {} — {}", spec.file_name, spec.detail)).size(11),
                ]
                .spacing(2),
            )
            .style(style::media_surface_style)
            .padding([6, 10])
            .width(Length::Fill),
        );
    }

    container(
        column![
            row![
                text("Hardware Scale & Model Profile")
                    .size(15)
                    .width(Length::Fill),
                text(selected.label()).size(12),
            ]
            .align_y(Alignment::Center),
            text(selected.summary()).size(12),
            tier_row_1,
            tier_row_2,
            tier_row_3,
            text("Assigned Models & Performance Targets").size(13),
            models_col,
        ]
        .spacing(8),
    )
    .style(style::card_style)
    .padding(14)
    .width(Length::Fill)
    .into()
}

fn util_row(label: &str, percent: f32) -> Element<'static, Message> {
    let clamped = percent.clamp(0.0, 100.0);
    row![
        text(format!("{label}: {clamped:.1}%"))
            .size(12)
            .width(Length::Fixed(185.0)),
        Canvas::new(UtilBarProgram { percent: clamped })
            .width(Length::Fill)
            .height(Length::Fixed(10.0)),
    ]
    .align_y(Alignment::Center)
    .spacing(10)
    .into()
}

struct UtilBarProgram {
    percent: f32,
}

impl canvas::Program<Message> for UtilBarProgram {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let palette = theme.extended_palette();
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), palette.background.strong.color);
        let fill_w = (bounds.width * (self.percent / 100.0)).max(0.0);
        if fill_w > 0.5 {
            let color = if self.percent >= 90.0 {
                palette.danger.base.color
            } else if self.percent >= 75.0 {
                palette.warning.base.color
            } else {
                palette.primary.base.color
            };
            frame.fill_rectangle(Point::ORIGIN, Size::new(fill_w, bounds.height), color);
        }
        vec![frame.into_geometry()]
    }
}

fn backend_tree<'a>(
    state: &'a StudioState,
    selected: &BackendDevice,
    expanded: &HashSet<ComputeBackend>,
    is_video: bool,
) -> Element<'a, Message> {
    let mut tree = column![].spacing(4);

    for backend_kind in ComputeBackend::ALL {
        let is_open = expanded.contains(&backend_kind);
        let arrow = if is_open { "▼" } else { "▶" };
        let cap_opt = state
            .config
            .capabilities
            .iter()
            .find(|c| c.backend == backend_kind && c.available);

        let score_suffix = cap_opt
            .map(|c| format!(" • Score {}", c.score))
            .unwrap_or_default();

        let devices: Vec<BackendDevice> = cap_opt
            .map(|c| c.devices.clone())
            .unwrap_or_else(|| {
                vec![BackendDevice {
                    id: format!("{}:0", backend_kind.label().to_lowercase()),
                    backend: backend_kind,
                    name: format!("Default {}", backend_kind.label()),
                }]
            });

        let toggle_msg = if is_video {
            Message::ToggleVideoBackendNode(backend_kind)
        } else {
            Message::ToggleAudioBackendNode(backend_kind)
        };

        tree = tree.push(
            button(
                text(format!(
                    "{arrow} {} ({} device{}){score_suffix}",
                    backend_kind.label(),
                    devices.len(),
                    if devices.len() == 1 { "" } else { "s" }
                ))
                .size(13),
            )
            .padding([4, 10])
            .style(style::de_button_secondary)
            .on_press(toggle_msg),
        );

        if is_open {
            for dev in devices {
                let is_selected = dev.id == selected.id;
                let prefix = if is_selected { "●" } else { "○" };
                let msg = if is_video {
                    Message::SelectVideoDevice(dev.clone())
                } else {
                    Message::SelectAudioDevice(dev.clone())
                };
                let btn = button(text(format!("   {prefix} {}", dev.name)).size(12))
                    .padding([4, 12])
                    .width(Length::Fill)
                    .on_press(msg);
                tree = tree.push(if is_selected {
                    btn.style(style::de_button_primary)
                } else {
                    btn.style(button::text)
                });
            }
        }
    }

    container(tree).padding([4, 8]).width(Length::Fill).into()
}
