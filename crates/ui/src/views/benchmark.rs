use iced::widget::canvas::{self, Canvas, Geometry};
use iced::widget::{button, column, container, image, row, scrollable, text};
use iced::{Alignment, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::state::{Message, StudioState};
use crate::views::style;

pub fn view(state: &StudioState) -> Element<'_, Message> {
    let models = &state.model_status;
    let logo = image(style::logo_handle())
        .width(Length::Fixed(52.0))
        .height(Length::Fixed(52.0));

    if !state.benchmark_running && !state.config.benchmark_completed && models.has_missing() {
        let step = container(text("Step 1 of 2  •  Model Setup").size(11))
            .style(style::status_pill_style(false, false))
            .padding([4, 10]);

        let logo_badge = container(logo)
            .style(style::card_style)
            .padding(4);

        let header = row![
            logo_badge,
            column![step, text("Download Studio Models").size(19)].spacing(6),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let description = text(
            "On-device AI models power Background Blur, Auto Framing, Eye Contact, AI Upscaling, Mic Denoise, and Live Captions.",
        )
        .size(12);

        let mut feature_list = column![].spacing(6);
        for m in &models.models {
            let status = if m.present { "Ready" } else { "Missing" };
            feature_list = feature_list.push(
                row![
                    text(m.feature_name.as_str())
                        .size(11)
                        .width(Length::Fill),
                    text(format!("~{} MB  [{}]", m.size_mb, status))
                        .size(11)
                        .width(Length::Fixed(115.0))
                        .align_x(Alignment::End),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }

        let list_card = container(
            scrollable(feature_list)
                .height(Length::Fixed(225.0))
                .width(Length::Fill),
        )
        .style(style::card_style)
        .padding([10, 12])
        .width(Length::Fill);

        let size_note = text(format!(
            "Missing: ~{} MB  •  Total catalog: ~{} MB",
            models.missing_size_mb, models.total_size_mb
        ))
        .size(12);

        let action: Element<'_, Message> = if state.downloading_models {
            let pct = (state.download_progress * 100.0).round() as u8;
            let current = state
                .download_current_model
                .as_deref()
                .unwrap_or("Preparing model downloads...");
            container(
                column![
                    row![
                        text(format!("Downloading: {current}"))
                            .size(12)
                            .width(Length::Fill),
                        text(format!("{pct}%")).size(12),
                    ]
                    .align_y(Alignment::Center),
                    Canvas::new(BenchmarkProgressBar {
                        progress: state.download_progress,
                    })
                    .width(Length::Fill)
                    .height(Length::Fixed(10.0)),
                ]
                .spacing(6),
            )
            .style(style::card_style)
            .padding(10)
            .width(Length::Fill)
            .into()
        } else {
            row![
                button(text(format!(
                    "Download Models (~{} MB)",
                    models.missing_size_mb
                )))
                .padding([10, 16])
                .style(style::de_button_primary)
                .on_press(Message::DownloadModels),
                button(text("Proceed to Benchmark"))
                    .padding([10, 14])
                    .style(style::de_button_secondary)
                    .on_press(Message::SkipDownloadToBenchmark),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into()
        };

        let mut col = column![header, description, list_card, size_note, action]
            .spacing(12)
            .padding(20)
            .max_width(490);

        if let Some(err) = &state.model_download_error {
            col = col.push(
                container(text(err).size(12))
                    .style(style::warning_banner_style)
                    .padding(8)
                    .width(Length::Fill),
            );
        }

        return scrollable(
            container(col)
                .width(Length::Fill)
                .center_x(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    }

    let step = container(text("Step 2 of 2  •  Hardware Calibration").size(11))
        .style(style::status_pill_style(true, false))
        .padding([4, 10]);

    let header = row![
        logo,
        column![step, text("First-Time Hardware Benchmark").size(19)].spacing(6),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let clean_session_notice = container(
        text("Close all the apps and run on a clean session to exactly profile the device without any resource disturbance.")
            .size(13),
    )
    .style(style::card_style)
    .padding(12)
    .width(Length::Fill);

    let subtitle = text(
        "Probing CPU, GPU, NPU, and TPU backends to calibrate supported resolutions and effect levels.",
    )
    .size(13);

    let p = &state.settings.pressure;
    let status: Element<'_, Message> = if state.benchmark_running {
        let current_backend = state
            .benchmark_current
            .map(|b| b.label())
            .unwrap_or("Initializing");
        let pct = (state.benchmark_progress * 100.0).round() as u8;

        let active_line = if let Some((cat, model_name, backend)) = &state.benchmark_current_model {
            format!(
                "Category: {}  •  Model: {}  •  Backend: {}",
                cat.label(),
                model_name,
                backend.label()
            )
        } else {
            format!("Probing hardware backend: {current_backend}...")
        };

        let mut results_col = column![].spacing(4);
        for entry in state.benchmark_model_results.iter().rev() {
            let status_tag = if !entry.compatible {
                "Incompatible"
            } else if entry.optimal {
                "★ Optimal"
            } else {
                "OK"
            };
            results_col = results_col.push(
                row![
                    text(format!("{} • {}", entry.category.short_key(), entry.model_name))
                        .size(11)
                        .width(Length::Fill),
                    text(format!(
                        "[{}] {:.1} ms ({})",
                        entry.backend.label(),
                        entry.latency_ms,
                        status_tag
                    ))
                    .size(11),
                ]
                .align_y(Alignment::Center),
            );
        }

        container(
            column![
                text({
                    let mut rparts = vec![format!("CPU {:.0}%", p.cpu_percent)];
                    if state.benchmark_results.iter().any(|c| c.backend == crate::backend::ComputeBackend::Gpu && c.available) {
                        rparts.push(format!("GPU {:.0}%", p.gpu_percent));
                    }
                    if state.benchmark_results.iter().any(|c| c.backend == crate::backend::ComputeBackend::Npu && c.available) {
                        rparts.push(format!("NPU {:.0}%", p.npu_percent));
                    }
                    if state.benchmark_results.iter().any(|c| c.backend == crate::backend::ComputeBackend::Tpu && c.available) {
                        rparts.push(format!("TPU {:.0}%", p.tpu_percent));
                    }
                    rparts.push(format!("RAM+Swap {:.0}%", p.memory_swap_percent));
                    format!("Resources: {}", rparts.join("  •  "))
                })
                .size(12),
                row![
                    text(active_line).size(12).width(Length::Fill),
                    text(format!("{pct}%")).size(12),
                ]
                .align_y(Alignment::Center),
                Canvas::new(BenchmarkProgressBar {
                    progress: state.benchmark_progress,
                })
                .width(Length::Fill)
                .height(Length::Fixed(12.0)),
                scrollable(results_col).height(Length::Fixed(150.0)),
            ]
            .spacing(8),
        )
        .style(style::card_style)
        .padding(12)
        .width(Length::Fill)
        .into()
    } else if state.config.capabilities.is_empty() {
        button("Start Benchmark")
            .padding([10, 18])
            .style(style::de_button_primary)
            .on_press(Message::RunBenchmark)
            .into()
    } else {
        let mut list = column![].spacing(8);
        for cap in &state.config.capabilities {
            let res_list = cap
                .supported_resolutions_p
                .iter()
                .map(|r| format!("{r}p"))
                .collect::<Vec<_>>()
                .join(", ");
            list = list.push(
                row![
                    text(cap.backend.label()).size(14).width(Length::Fixed(60.0)),
                    text(format!("Score: {}", cap.score))
                        .size(13)
                        .width(Length::Fixed(90.0)),
                    text(format!("Resolutions: {res_list}")).size(12),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        container(list)
            .style(style::card_style)
            .padding(12)
            .width(Length::Fill)
            .into()
    };

    scrollable(
        container(
            column![header, clean_session_notice, subtitle, status]
                .spacing(12)
                .padding(24)
                .max_width(480),
        )
        .width(Length::Fill)
        .center_x(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

struct BenchmarkProgressBar {
    progress: f32,
}

impl canvas::Program<Message> for BenchmarkProgressBar {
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
        let fill_w = (bounds.width * self.progress.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 0.5 {
            frame.fill_rectangle(
                Point::ORIGIN,
                Size::new(fill_w, bounds.height),
                palette.primary.base.color,
            );
        }
        vec![frame.into_geometry()]
    }
}
