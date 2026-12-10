use iced::widget::canvas::{self, Canvas, Geometry};
use iced::widget::{button, column, container, pick_list, radio, row, scrollable, space, stack, text, toggler};
use iced::{Alignment, Border, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::backend::{BackendDevice, ComputeBackend};
use crate::models::{evaluate_model_suitability, models_for_category, ModelCategory, ModelSuitability};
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

    let model_catalog_card_el = model_catalog_card(state);

    let backends_card = container(
        column![
            text("Compute Backends").size(15),
            text(format!("Video: {} ({})", settings.video_device.backend, settings.video_device.name)).size(12),
            backend_radio_row(state, &settings.video_device, true),
            text(format!("Audio: {} ({})", settings.audio_device.backend, settings.audio_device.name)).size(12),
            backend_radio_row(state, &settings.audio_device, false),
        ]
        .spacing(8),
    )
    .style(style::card_style)
    .padding(14)
    .width(Length::Fill);

    let mut util_col = column![
        text("Backend Utilization").size(15),
        util_row("CPU", p.cpu_percent),
    ]
    .spacing(8);
    if is_backend_present(state, ComputeBackend::Gpu) {
        util_col = util_col.push(util_row("GPU", p.gpu_percent));
    }
    if is_backend_present(state, ComputeBackend::Npu) {
        util_col = util_col.push(util_row("NPU", p.npu_percent));
    }
    if is_backend_present(state, ComputeBackend::Tpu) {
        util_col = util_col.push(util_row("TPU", p.tpu_percent));
    }
    util_col = util_col.push(util_row(
        &format!("RAM + Swap ({:.1} MB app)", p.memory_mb),
        p.memory_swap_percent,
    ));

    let utilization_card = container(util_col)
    .style(style::card_style)
    .padding(14)
    .width(Length::Fill);

    let action_row = row![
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
        model_catalog_card_el,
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

fn model_catalog_card(state: &StudioState) -> Element<'_, Message> {
    let mut categories_col = column![].spacing(10);

    for cat in ModelCategory::ALL {
        let selected_id = state
            .settings
            .selected_models
            .get(&cat)
            .map(|s| s.as_str());
        let mut cat_col = column![text(cat.label()).size(13)].spacing(6);

        for spec in models_for_category(cat) {
            if !is_backend_present(state, spec.backend) {
                continue;
            }
            let suit = evaluate_model_suitability(
                spec,
                &state.config.capabilities,
                &state.config.model_benchmarks,
            );
            let is_selected = selected_id == Some(spec.id);
            let bench_latency = state
                .config
                .model_benchmarks
                .iter()
                .find(|b| b.model_id == spec.id)
                .map(|b| format!("{:.1} ms", b.latency_ms))
                .unwrap_or_else(|| spec.target_perf.to_string());

            let is_installed = spec.file_name == "built-in"
                || state
                    .model_status
                    .models
                    .iter()
                    .find(|m| m.id == spec.id)
                    .map(|m| m.present)
                    .unwrap_or(false);
            let disk_tag = if spec.file_name == "built-in" {
                "Built-in"
            } else if is_installed {
                "Ready"
            } else {
                "Not Downloaded"
            };

            let row_el: Element<'_, Message> = if suit == ModelSuitability::Incompatible {
                // Struck-out + disabled row for models incompatible with benchmarked hardware
                let struck_name = stack![
                    text(spec.name)
                        .size(12)
                        .style(|theme: &Theme| {
                            let mut c = theme.extended_palette().background.base.text;
                            c.a = 0.65;
                            text::Style { color: Some(c) }
                        }),
                    container(space().width(Length::Fill).height(Length::Fixed(1.0)))
                        .style(|theme: &Theme| container::Style {
                            background: Some(theme.extended_palette().danger.base.color.into()),
                            ..Default::default()
                        })
                        .width(Length::Fill)
                        .center_y(Length::Fill),
                ];
                container(
                    row![
                        text("✕")
                            .size(12)
                            .style(|theme: &Theme| text::Style {
                                color: Some(theme.extended_palette().danger.base.color),
                            })
                            .width(Length::Fixed(18.0)),
                        column![
                            struck_name,
                            text(format!(
                                "[{}] {} • Incompatible on this device",
                                spec.backend, bench_latency
                            ))
                            .size(10)
                            .style(|theme: &Theme| {
                                let mut c = theme.extended_palette().background.base.text;
                                c.a = 0.65;
                                text::Style { color: Some(c) }
                            }),
                        ]
                        .width(Length::Fill),
                    ]
                    .align_y(Alignment::Center)
                    .spacing(6),
                )
                .style(style::media_surface_style)
                .padding([6, 10])
                .width(Length::Fill)
                .into()
            } else {
                let badge = match suit {
                    ModelSuitability::Optimal => format!("★ Optimal • {}", spec.backend),
                    ModelSuitability::Compatible => format!("OK • {}", spec.backend),
                    ModelSuitability::Incompatible => unreachable!(),
                };
                let model_id = spec.id.to_string();
                let rad = radio(
                    format!("{}  [{}]", spec.name, badge),
                    spec.id,
                    selected_id,
                    move |_| Message::SelectCategoryModel(cat, model_id.clone()),
                )
                .size(15)
                .text_size(12);

                let is_optimal = suit == ModelSuitability::Optimal;
                container(
                    column![
                        rad,
                        text(format!(
                            "    {} • {} • {} ({})",
                            bench_latency,
                            disk_tag,
                            spec.detail,
                            if is_selected { "Selected" } else { "Available" }
                        ))
                        .size(10),
                    ]
                    .spacing(2),
                )
                .style(move |theme: &Theme| {
                    if is_optimal {
                        let palette = theme.extended_palette();
                        let mut bg = palette.success.weak.color;
                        bg.a = 0.22;
                        let mut border_col = palette.success.base.color;
                        border_col.a = 0.65;
                        container::Style {
                            background: Some(bg.into()),
                            border: Border {
                                color: border_col,
                                width: 1.0,
                                radius: 6.0.into(),
                            },
                            ..Default::default()
                        }
                    } else {
                        container::Style::default()
                    }
                })
                .padding([6, 10])
                .width(Length::Fill)
                .into()
            };

            cat_col = cat_col.push(row_el);
        }

        categories_col = categories_col.push(
            container(cat_col)
                .style(style::media_surface_style)
                .padding(10)
                .width(Length::Fill),
        );
    }

    let mut footer_row = row![
        button("Master Apply")
            .padding([8, 14])
            .style(style::de_button_primary)
            .on_press(Message::MasterApplyModels),
    ]
    .spacing(10);

    if state.model_status.has_missing() {
        let dl_label = if state.downloading_models {
            "Downloading All Models...".to_string()
        } else {
            format!(
                "Download All Models (~{} MB)",
                state.model_status.missing_size_mb
            )
        };
        let mut dl_btn = button(text(dl_label))
            .padding([8, 12])
            .style(style::de_button_secondary);
        if !state.downloading_models {
            dl_btn = dl_btn.on_press(Message::DownloadModels);
        }
        footer_row = footer_row.push(dl_btn);
    } else {
        footer_row = footer_row.push(
            button("Remove Unused Models")
                .padding([8, 12])
                .style(style::de_button_secondary)
                .on_press(Message::RemoveUnusedModels),
        );
    }

    container(
        column![
            row![
                text("AI Models & Benchmark Selection")
                    .size(15)
                    .width(Length::Fill),
                text("★ Highlighted = Optimal").size(11),
            ]
            .align_y(Alignment::Center),
            text("Models are grouped by function and marked by benchmark latency & backend compatibility.")
                .size(12),
            categories_col,
            footer_row,
        ]
        .spacing(10),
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

fn backend_radio_row<'a>(
    state: &'a StudioState,
    selected: &BackendDevice,
    is_video: bool,
) -> Element<'a, Message> {
    let mut entries: Vec<(BackendDevice, String)> = Vec::new();
    for backend_kind in ComputeBackend::ALL {
        if !is_backend_present(state, backend_kind) {
            continue;
        }
        let cap_opt = state
            .config
            .capabilities
            .iter()
            .find(|c| c.backend == backend_kind && c.available);
        let base_label = match backend_kind {
            ComputeBackend::Cpu => "Cpu",
            ComputeBackend::Gpu => "Gpu",
            ComputeBackend::Npu => "Npu",
            ComputeBackend::Tpu => "Tpu",
        };
        if let Some(cap) = cap_opt {
            if cap.devices.is_empty() {
                let dev = BackendDevice {
                    id: format!("{}:0", backend_kind.label().to_lowercase()),
                    backend: backend_kind,
                    name: format!("Default {}", backend_kind.label()),
                };
                entries.push((dev, format!("{base_label}: {}", cap.score)));
            } else {
                for (idx, dev) in cap.devices.iter().enumerate() {
                    let tag = if idx == 0 {
                        base_label.to_string()
                    } else {
                        format!("{base_label}{}", idx + 1)
                    };
                    entries.push((dev.clone(), format!("{tag}: {}", cap.score)));
                }
            }
        } else {
            let dev = BackendDevice {
                id: format!("{}:0", backend_kind.label().to_lowercase()),
                backend: backend_kind,
                name: format!("{} (N/A)", backend_kind.label()),
            };
            entries.push((dev, format!("{base_label}: N/A")));
        }
    }

    let selected_idx = entries
        .iter()
        .position(|(d, _)| d.id == selected.id || d.backend == selected.backend)
        .unwrap_or(0);

    let devices_for_cb: Vec<BackendDevice> = entries.iter().map(|(d, _)| d.clone()).collect();
    let mut radio_row = row![].spacing(10).align_y(Alignment::Center);
    for (idx, (_, label)) in entries.into_iter().enumerate() {
        let devs = devices_for_cb.clone();
        let r = radio(label, idx, Some(selected_idx), move |chosen| {
            let dev = devs[chosen].clone();
            if is_video {
                Message::SelectVideoDevice(dev)
            } else {
                Message::SelectAudioDevice(dev)
            }
        })
        .size(15)
        .text_size(12)
        .width(Length::Fill);
        radio_row = radio_row.push(r);
    }

    container(radio_row)
        .style(style::media_surface_style)
        .padding([8, 10])
        .width(Length::Fill)
        .into()
}


fn is_backend_present(state: &StudioState, backend: ComputeBackend) -> bool {
    if state.config.capabilities.is_empty() {
        return backend == ComputeBackend::Cpu;
    }
    state
        .config
        .capabilities
        .iter()
        .any(|c| c.backend == backend && c.available && !c.devices.is_empty())
}
