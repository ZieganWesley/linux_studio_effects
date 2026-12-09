use iced::widget::canvas::{self, Canvas, Geometry};
use iced::widget::{button, column, container, image, row, text};
use iced::{Alignment, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::state::{Message, StudioState};
use crate::views::style;

pub fn view(state: &StudioState) -> Element<'_, Message> {
    let models = &state.model_status;
    let logo = image(style::logo_handle())
        .width(Length::Fixed(52.0))
        .height(Length::Fixed(52.0));

    if models.has_missing() {
        let step = container(text("Step 1 of 2  •  Model Setup").size(11))
            .style(style::status_pill_style(false, false))
            .padding([4, 10]);

        let header = row![
            logo,
            column![step, text("Download Required Studio Models").size(19)].spacing(6),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let description = text(
            "The following on-device AI models are required for Webcam Upscaling, Background Blur, Eye Contact, Auto Framing, Mic Denoise, and Live Captions.",
        )
        .size(13);

        let mut feature_list = column![].spacing(6);
        for m in &models.models {
            let status = if m.present { "Installed" } else { "Missing" };
            feature_list = feature_list.push(
                row![
                    text(format!("• {}", m.feature_name))
                        .size(12)
                        .width(Length::Fill),
                    text(format!("~{} MB  [{}]", m.size_mb, status)).size(12),
                ]
                .align_y(Alignment::Center),
            );
        }

        let list_card = container(feature_list)
            .style(style::card_style)
            .padding(12)
            .width(Length::Fill);

        let size_note = text(format!(
            "Approximate download size: ~{} MB  (Total pack: ~{} MB)",
            models.missing_size_mb, models.total_size_mb
        ))
        .size(13);

        let action: Element<'_, Message> = if state.downloading_models {
            text("Downloading models...").size(14).into()
        } else {
            button(text(format!(
                "Download Models (~{} MB)",
                models.missing_size_mb
            )))
            .padding([10, 18])
            .style(style::de_button_primary)
            .on_press(Message::DownloadModels)
            .into()
        };

        let mut col = column![header, description, list_card, size_note, action]
            .spacing(12)
            .padding(24)
            .max_width(480);

        if let Some(err) = &state.model_download_error {
            col = col.push(
                container(text(err).size(12))
                    .style(style::warning_banner_style)
                    .padding(8)
                    .width(Length::Fill),
            );
        }

        return container(col)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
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
        "Probing CPU, GPU, and NPU backends to calibrate supported resolutions and effect levels.",
    )
    .size(13);

    let p = &state.settings.pressure;
    let status: Element<'_, Message> = if state.benchmark_running {
        let current_label = state
            .benchmark_current
            .map(|b| b.label())
            .unwrap_or("Initializing");
        let pct = (state.benchmark_progress * 100.0).round() as u8;

        container(
            column![
                text(format!(
                    "Resources: CPU {:.0}%  •  GPU {:.0}%  •  NPU {:.0}%  •  RAM+Swap {:.0}%",
                    p.cpu_percent, p.gpu_percent, p.npu_percent, p.memory_swap_percent
                ))
                .size(12),
                row![
                    text(format!("Benchmarking {current_label}...")).size(13).width(Length::Fill),
                    text(format!("{pct}%")).size(13),
                ]
                .align_y(Alignment::Center),
                Canvas::new(BenchmarkProgressBar {
                    progress: state.benchmark_progress,
                })
                .width(Length::Fill)
                .height(Length::Fixed(12.0)),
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

    container(
        column![header, clean_session_notice, subtitle, status]
            .spacing(12)
            .padding(24)
            .max_width(480),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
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
