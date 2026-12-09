use iced::widget::{
    button, column, container, image, pick_list, row, scrollable, slider, stack, text, toggler,
};
use iced::{Alignment, Border, Color, Element, Length};

use crate::state::{
    BackgroundEffect, EyeContactMode, Message, OverlayPosition, StudioState, UpscaleMode,
    VideoSubTab,
};
use crate::views::style;

pub fn view(state: &StudioState) -> Element<'_, Message> {
    let sub_tabs = row![
        sub_tab_button("Webcam", VideoSubTab::Webcam, state.video_sub_tab),
        sub_tab_button("Captions", VideoSubTab::Captions, state.video_sub_tab),
    ]
    .spacing(8)
    .padding([10, 16]);

    let content = match state.video_sub_tab {
        VideoSubTab::Webcam => webcam_view(state),
        VideoSubTab::Captions => captions_view(state),
    };

    column![sub_tabs, scrollable(content).height(Length::Fill)]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn sub_tab_button(label: &str, tab: VideoSubTab, active: VideoSubTab) -> Element<'_, Message> {
    let btn = button(
        text(label)
            .size(13)
            .width(Length::Fill)
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([7, 14])
    .on_press(Message::SelectVideoSubTab(tab));
    if tab == active {
        btn.style(style::de_button_primary).into()
    } else {
        btn.style(style::de_button_secondary).into()
    }
}

fn webcam_view(state: &StudioState) -> Element<'_, Message> {
    let cam = &state.config.webcam;
    let supported_res = state.supported_resolutions();
    let upscale_modes = state.supported_upscale_modes();
    let vcaps = state.active_video_capabilities();
    let supports_blur = vcaps.map(|c| c.supports_portrait_blur).unwrap_or(true);
    let supports_eye = vcaps.map(|c| c.supports_eye_contact).unwrap_or(true);
    let supports_frame = vcaps.map(|c| c.supports_auto_framing).unwrap_or(true);

    let base_preview: Element<'_, Message> = if !state.preview_enabled {
        container(text("Webcam Live Preview Paused").size(13))
            .style(style::media_surface_style)
            .width(Length::Fill)
            .height(Length::Fixed(185.0))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else if let Some(handle) = &state.preview_handle {
        container(
            image(handle.clone())
                .width(Length::Fill)
                .height(Length::Fixed(185.0)),
        )
        .style(style::media_surface_style)
        .padding(4)
        .width(Length::Fill)
        .into()
    } else {
        container(text("Webcam Live Preview (waiting for frame...)").size(13))
            .style(style::media_surface_style)
            .width(Length::Fill)
            .height(Length::Fixed(185.0))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    };
    let preview: Element<'_, Message> =
        stack![base_preview, preview_overlay(state.preview_enabled)].into();

    let status_bar = container(
        row![
            text(format!(
                "Backend: {} ({})",
                state.settings.video_device.backend, state.settings.video_device.name
            ))
                .size(12)
                .width(Length::Fill),
            text(format!(
                "Live Delay: {:.1} ms",
                state.settings.pressure.video_delay_ms
            ))
            .size(12),
        ]
        .align_y(Alignment::Center),
    )
    .style(style::card_style)
    .padding([8, 12])
    .width(Length::Fill);

    let mut effects_card = column![
        text("Video Effects").size(14),
        labeled_row(
            "Image Upscale",
            pick_list(
                upscale_modes,
                Some(cam.upscale_mode),
                Message::SetUpscaleMode
            )
            .style(style::de_pick_list)
            .width(Length::Fixed(170.0))
            .into()
        ),
    ]
    .spacing(12);

    if cam.upscale_mode == UpscaleMode::Custom {
        let pct = (cam.custom_upscale * 100.0).round() as u8;
        effects_card = effects_card.push(
            row![
                text(format!("Custom Upscale ({pct}%)"))
                    .size(13)
                    .width(Length::Fill),
                slider(0.0..=1.0, cam.custom_upscale, Message::SetCustomUpscale)
                    .step(0.05_f32)
                    .style(style::de_slider)
                    .width(Length::Fixed(170.0)),
            ]
            .align_y(Alignment::Center)
            .spacing(12),
        );
    }

    let res_options: Vec<ResolutionOption> =
        supported_res.into_iter().map(ResolutionOption).collect();
    let selected_res = Some(ResolutionOption(cam.resolution_p));

    effects_card = effects_card
        .push(labeled_row(
            "Resolution",
            pick_list(res_options, selected_res, |opt| Message::SetResolution(opt.0))
                .style(style::de_pick_list)
                .width(Length::Fixed(170.0))
                .into(),
        ))
        .push(labeled_row(
            "Background Effect",
            if supports_blur {
                pick_list(
                    BackgroundEffect::ALL.as_slice(),
                    Some(cam.background),
                    Message::SetBackgroundEffect,
                )
                .style(style::de_pick_list)
                .width(Length::Fixed(170.0))
                .into()
            } else {
                text("Unsupported on backend").size(12).into()
            },
        ))
        .push(labeled_row(
            "Eye Contact",
            if supports_eye {
                pick_list(
                    EyeContactMode::ALL.as_slice(),
                    Some(cam.eye_contact),
                    Message::SetEyeContact,
                )
                .style(style::de_pick_list)
                .width(Length::Fixed(170.0))
                .into()
            } else {
                text("Unsupported on backend").size(12).into()
            },
        ))
        .push(
            row![
                text("Automatic Framing").size(14).width(Length::Fill),
                if supports_frame {
                    Element::from(toggler(cam.auto_framing).on_toggle(Message::ToggleAutoFraming))
                } else {
                    Element::from(text("Unsupported on backend").size(12))
                },
            ]
            .align_y(Alignment::Center),
        );

    column![
        preview,
        status_bar,
        container(effects_card)
            .style(style::card_style)
            .padding(14)
            .width(Length::Fill),
    ]
    .spacing(12)
    .padding([4, 16])
    .into()
}

pub fn captions_view(state: &StudioState) -> Element<'_, Message> {
    let cap = &state.config.captions;
    let languages = vec![
        "English (Auto)".to_string(),
        "Spanish".to_string(),
        "French".to_string(),
        "German".to_string(),
        "Japanese".to_string(),
    ];
    let fonts = vec![
        "Sans".to_string(),
        "Inter".to_string(),
        "Noto Sans".to_string(),
        "Monospace".to_string(),
    ];
    let bg_presets = vec![
        "#111114CC".to_string(),
        "#000000EE".to_string(),
        "#1E293BCC".to_string(),
        "#FFFFFFCC".to_string(),
    ];

    let (bg_color, fg_color) = parse_hex_rgba(&cap.bg_hex);
    let caption_pill = container(
        text(format!("Sample Live Caption ({})", cap.language))
            .size(cap.font_size.min(22) as f32)
            .color(fg_color),
    )
    .style(move |_| container::Style {
        background: Some(bg_color.into()),
        border: Border {
            radius: 6.0.into(),
            ..Default::default()
        },
        ..Default::default()
    })
    .padding([6, 12]);

    let mut stage_box = container(caption_pill)
        .style(style::media_surface_style)
        .padding(12)
        .width(Length::Fill)
        .height(Length::Fixed(110.0));

    stage_box = match cap.position {
        OverlayPosition::Top => stage_box.align_x(Alignment::Center).align_y(Alignment::Start),
        OverlayPosition::Bottom => stage_box.align_x(Alignment::Center).align_y(Alignment::End),
        OverlayPosition::BottomLeft => stage_box.align_x(Alignment::Start).align_y(Alignment::End),
        OverlayPosition::BottomRight => stage_box.align_x(Alignment::End).align_y(Alignment::End),
    };
    let stage: Element<'_, Message> =
        stack![stage_box, preview_overlay(state.preview_enabled)].into();

    let settings_card = container(
        column![
            row![
                text("Live Captions").size(14).width(Length::Fill),
                toggler(cap.enabled).on_toggle(Message::ToggleCaptions),
            ]
            .align_y(Alignment::Center),
            labeled_row(
                "Language",
                pick_list(languages, Some(cap.language.clone()), Message::SetCaptionsLanguage)
                    .style(style::de_pick_list)
                    .width(Length::Fixed(180.0))
                    .into(),
            ),
            labeled_row(
                "Font Family",
                pick_list(fonts, Some(cap.font_family.clone()), Message::SetCaptionsFont)
                    .style(style::de_pick_list)
                    .width(Length::Fixed(180.0))
                    .into(),
            ),
            row![
                text(format!("Font Size ({}px)", cap.font_size))
                    .size(14)
                    .width(Length::Fill),
                slider(12..=36, cap.font_size, Message::SetCaptionsFontSize)
                    .style(style::de_slider)
                    .width(Length::Fixed(180.0)),
            ]
            .align_y(Alignment::Center),
            labeled_row(
                "Background Color",
                pick_list(bg_presets, Some(cap.bg_hex.clone()), Message::SetCaptionsBgHex)
                    .style(style::de_pick_list)
                    .width(Length::Fixed(180.0))
                    .into(),
            ),
            labeled_row(
                "Overlay Position",
                pick_list(
                    OverlayPosition::ALL.as_slice(),
                    Some(cap.position),
                    Message::SetCaptionsPosition,
                )
                .style(style::de_pick_list)
                .width(Length::Fixed(180.0))
                .into(),
            ),
        ]
        .spacing(12),
    )
    .style(style::card_style)
    .padding(14)
    .width(Length::Fill);

    column![stage, settings_card]
        .spacing(12)
        .padding([4, 16])
        .into()
}

fn parse_hex_rgba(hex: &str) -> (Color, Color) {
    let trimmed = hex.trim_start_matches('#');
    if trimmed.len() >= 6 {
        let r = u8::from_str_radix(&trimmed[0..2], 16).unwrap_or(17);
        let g = u8::from_str_radix(&trimmed[2..4], 16).unwrap_or(17);
        let b = u8::from_str_radix(&trimmed[4..6], 16).unwrap_or(20);
        let a = if trimmed.len() >= 8 {
            u8::from_str_radix(&trimmed[6..8], 16).unwrap_or(204)
        } else {
            204
        };
        let luma = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
        let fg = if luma > 0.6 {
            Color::from_rgb8(20, 20, 24)
        } else {
            Color::from_rgb8(245, 245, 248)
        };
        (Color::from_rgba8(r, g, b, a as f32 / 255.0), fg)
    } else {
        (Color::from_rgba8(17, 17, 20, 0.8), Color::WHITE)
    }
}

fn labeled_row<'a>(label: &'a str, control: Element<'a, Message>) -> Element<'a, Message> {
    row![text(label).size(14).width(Length::Fill), control]
        .align_y(Alignment::Center)
        .spacing(12)
        .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ResolutionOption(u16);

impl std::fmt::Display for ResolutionOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}p", self.0)
    }
}

pub fn preview_overlay<'a>(enabled: bool) -> Element<'a, Message> {
    let label = if enabled {
        "⏸ Stop Preview"
    } else {
        "▶ Live Preview"
    };
    container(
        button(text(label).size(12))
            .padding([7, 14])
            .style(style::preview_overlay_button)
            .on_press(Message::ToggleLivePreview),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .into()
}
