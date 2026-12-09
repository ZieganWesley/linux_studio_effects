pub mod audio;
pub mod benchmark;
pub mod settings;
pub mod style;
pub mod video;

use iced::widget::{button, column, container, image, row, text, toggler};
use iced::{Alignment, Element, Length};

use crate::state::{AppRoute, MainTab, Message, StudioState};

/// Root view with logo, master switch, status pill, global suspend banner, and 3-tab bottom bar.
pub fn root_view(state: &StudioState) -> Element<'_, Message> {
    match state.route {
        AppRoute::Benchmark => benchmark::view(state),
        AppRoute::Main => {
            let (any_active, _) = state.active_status_summary();
            let pill_label = if !state.config.master_enabled {
                "Disabled"
            } else if state.settings.suspended {
                "Suspended"
            } else if any_active {
                "Active"
            } else {
                "Idle"
            };

            let logo = image(style::logo_handle())
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0));

            let top_bar = container(
                row![
                    logo,
                    column![
                        text("Linux Studio Effects").size(15),
                        text(format!(
                            "Video: {}  •  Audio: {}",
                            state.settings.video_device.backend.label(),
                            state.settings.audio_device.backend.label()
                        ))
                        .size(11),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    row![
                        text("Master").size(12),
                        toggler(state.config.master_enabled).on_toggle(Message::ToggleMaster),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    container(text(pill_label).size(11))
                        .style(style::status_pill_style(
                            any_active,
                            state.settings.suspended || !state.config.master_enabled
                        ))
                        .padding([4, 10]),
                ]
                .align_y(Alignment::Center)
                .spacing(10),
            )
            .padding([10, 16])
            .width(Length::Fill);

            let divider_top = container(text("").size(1))
                .style(style::divider_style)
                .width(Length::Fill)
                .height(Length::Fixed(1.0));

            let content = match state.main_tab {
                MainTab::Video => video::view(state),
                MainTab::Audio => audio::view(state),
                MainTab::Settings => settings::view(state),
            };

            let divider_bottom = container(text("").size(1))
                .style(style::divider_style)
                .width(Length::Fill)
                .height(Length::Fixed(1.0));

            let bottom_nav = container(
                row![
                    nav_button("Video", MainTab::Video, state.main_tab),
                    nav_button("Audio", MainTab::Audio, state.main_tab),
                    nav_button("Settings", MainTab::Settings, state.main_tab),
                ]
                .spacing(8)
                .padding([8, 12])
                .align_y(Alignment::Center),
            )
            .width(Length::Fill);

            let mut root = column![top_bar, divider_top];

            if state.settings.suspended {
                root = root.push(
                    container(
                        row![
                            text("Services suspended: low system resources available")
                                .size(12)
                                .width(Length::Fill),
                            button("Resume")
                                .padding([4, 12])
                                .style(style::de_button_primary)
                                .on_press(Message::ResumeFromSuspend),
                        ]
                        .align_y(Alignment::Center)
                        .spacing(8),
                    )
                    .style(style::warning_banner_style)
                    .padding([8, 16])
                    .width(Length::Fill),
                );
            }

            root.push(container(content).height(Length::Fill).width(Length::Fill))
                .push(divider_bottom)
                .push(bottom_nav)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
    }
}

fn nav_button(label: &str, tab: MainTab, active: MainTab) -> Element<'_, Message> {
    let is_active = tab == active;
    let btn = button(
        text(label)
            .size(14)
            .width(Length::Fill)
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 12])
    .on_press(Message::SelectMainTab(tab));

    if is_active {
        btn.style(style::de_button_primary).into()
    } else {
        btn.style(style::de_button_secondary).into()
    }
}
