use iced::widget::canvas::{self, Canvas, Geometry, Path};
use iced::widget::{button, column, container, pick_list, row, scrollable, slider, stack, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::backend::WaveformSample;
use crate::state::{AudioSubTab, DenoiseMode, Message, StudioState};
use crate::views::style;
use crate::views::video::{captions_view, preview_overlay};

pub fn view(state: &StudioState) -> Element<'_, Message> {
    let sub_tabs = row![
        sub_tab_button("Audio Input", AudioSubTab::Input, state.audio_sub_tab),
        sub_tab_button("Audio Output", AudioSubTab::Output, state.audio_sub_tab),
    ]
    .spacing(8)
    .padding([10, 16]);

    let content = match state.audio_sub_tab {
        AudioSubTab::Input => audio_input_view(state),
        AudioSubTab::Output => captions_view(state),
    };

    column![sub_tabs, scrollable(content).height(Length::Fill)]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn sub_tab_button(label: &str, tab: AudioSubTab, active: AudioSubTab) -> Element<'_, Message> {
    let btn = button(
        text(label)
            .size(13)
            .width(Length::Fill)
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([7, 14])
    .on_press(Message::SelectAudioSubTab(tab));
    if tab == active {
        btn.style(style::de_button_primary).into()
    } else {
        btn.style(style::de_button_secondary).into()
    }
}

fn audio_input_view(state: &StudioState) -> Element<'_, Message> {
    let audio = &state.config.audio_input;
    let acaps = state.active_audio_capabilities();
    let supports_denoise = acaps.map(|c| c.supports_mic_denoise).unwrap_or(true);

    let status_bar = container(
        row![
            text(format!(
                "Backend: {} ({})",
                state.settings.audio_device.backend, state.settings.audio_device.name
            ))
                .size(12)
                .width(Length::Fill),
            text(format!(
                "Live Delay: {:.1} ms",
                state.settings.pressure.audio_delay_ms
            ))
            .size(12),
        ]
        .align_y(Alignment::Center),
    )
    .style(style::card_style)
    .padding([8, 12])
    .width(Length::Fill);

    let mut denoise_card = column![
        text("Microphone Processing").size(14),
        row![
            text("Mic Denoise").size(14).width(Length::Fill),
            if supports_denoise {
                Element::from(
                    pick_list(
                        DenoiseMode::ALL.as_slice(),
                        Some(audio.denoise_mode),
                        Message::SetDenoiseMode,
                    )
                    .style(style::de_pick_list)
                    .width(Length::Fixed(160.0)),
                )
            } else {
                Element::from(text("Unsupported on backend").size(12))
            },
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(12);

    if audio.denoise_mode == DenoiseMode::Custom {
        let pct = (audio.custom_strength * 100.0).round() as u8;
        denoise_card = denoise_card.push(
            row![
                text(format!("Denoise Strength ({pct}%)"))
                    .size(13)
                    .width(Length::Fill),
                slider(0.0..=1.0, audio.custom_strength, Message::SetDenoiseStrength)
                    .step(0.05_f32)
                    .style(style::de_slider)
                    .width(Length::Fixed(160.0)),
            ]
            .align_y(Alignment::Center),
        );
    }

    let waveform_surface = container(
        Canvas::new(WaveformProgram {
            samples: &state.waveform,
        })
        .width(Length::Fill)
        .height(Length::Fixed(140.0)),
    )
    .style(style::media_surface_style)
    .padding(4)
    .width(Length::Fill);
    let waveform: Element<'_, Message> =
        stack![waveform_surface, preview_overlay(state.preview_enabled)].into();

    let record_label = if audio.is_recording {
        "● Stop Recording"
    } else {
        "Record Sample"
    };
    let mut record_btn = button(text(record_label))
        .padding([8, 14])
        .on_press(Message::ToggleRecord);
    if audio.is_recording {
        record_btn = record_btn.style(button::danger);
    } else {
        record_btn = record_btn.style(style::de_button_secondary);
    }

    let playback_label = if audio.is_playing {
        "Playing Sample..."
    } else {
        "Playback Sample"
    };
    let mut playback_btn = button(text(playback_label))
        .padding([8, 14])
        .style(style::de_button_secondary);
    if audio.has_recording {
        playback_btn = playback_btn.on_press(Message::PlaybackRecorded);
    }

    let waveform_card = container(
        column![
            row![
                text("Live Waveform Preview").size(13).width(Length::Fill),
                text("Gray: Raw  •  Blue: Denoised").size(11),
            ]
            .align_y(Alignment::Center),
            waveform,
            text("Tip: Set Denoise Strength to 0% to record & hear raw mic noise before applying.")
                .size(11),
            row![record_btn, playback_btn].spacing(10),
        ]
        .spacing(10),
    )
    .style(style::card_style)
    .padding(14)
    .width(Length::Fill);

    column![
        status_bar,
        container(denoise_card)
            .style(style::card_style)
            .padding(14)
            .width(Length::Fill),
        waveform_card,
    ]
    .spacing(12)
    .padding([4, 16])
    .into()
}

struct WaveformProgram<'a> {
    samples: &'a [WaveformSample],
}

impl<'a> canvas::Program<Message> for WaveformProgram<'a> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill_rectangle(
            Point::ORIGIN,
            bounds.size(),
            Color::from_rgb8(0x16, 0x16, 0x1A),
        );

        let mid_y = bounds.height / 2.0;
        let count = self.samples.len().max(1);
        let bar_w = (bounds.width / count as f32).max(2.0);

        for (i, sample) in self.samples.iter().enumerate() {
            let x = i as f32 * bar_w;
            let raw_h = (sample.raw_amplitude * (bounds.height * 0.45)).max(2.0);
            let den_h = (sample.denoised_amplitude * (bounds.height * 0.45)).max(2.0);

            frame.fill_rectangle(
                Point::new(x, mid_y - raw_h),
                Size::new((bar_w - 1.5).max(1.0), raw_h * 2.0),
                Color::from_rgba8(180, 180, 195, 0.35),
            );

            frame.fill_rectangle(
                Point::new(x, mid_y - den_h),
                Size::new((bar_w - 1.5).max(1.0), den_h * 2.0),
                Color::from_rgb8(53, 132, 228),
            );
        }

        let center_line = Path::line(Point::new(0.0, mid_y), Point::new(bounds.width, mid_y));
        frame.stroke(
            &center_line,
            canvas::Stroke::default()
                .with_color(Color::from_rgba8(255, 255, 255, 0.15))
                .with_width(1.0),
        );

        vec![frame.into_geometry()]
    }
}
