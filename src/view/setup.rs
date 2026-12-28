use super::*;
use ueye::core::heading::TextAlign;

pub(super) fn last_connected(when: u64) -> String {
    use std::time::SystemTime;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let minutes = now.saturating_sub(when) / 60;
    let time = match minutes {
        0 => tr("Just now").to_string(),
        1..60 => tr_with("{} min", minutes),
        60..1440 => tr_with("{} h", minutes / 60),
        _ => tr_with("{} d", minutes / 1440),
    };
    format!("{}   ·   {time}", tr("Last connected"))
}

impl Panel {
    pub(super) fn access_card(&self) -> View {
        shimmer(
            Surface::new()
                .padding(Size::Lg)
                .corner_radius(Size::Lg)
                .child(self.permission_status()),
        )
    }

    #[cfg(target_os = "macos")]
    fn mac_access(&self) -> View {
        use relay_keyboard::{ACCESSIBILITY, INPUT_MONITORING};
        let r = &self.state.runtime;
        let ready = r.permissions.is_empty();
        let mut body = group().gap(LG).child(
            group()
                .gap(XS)
                .child(eyebrow(if r.input_blocked {
                    "Sharing paused"
                } else {
                    "Input access"
                }))
                .child(
                    Label::new(tr(if ready {
                        "Input access granted"
                    } else {
                        "Allow input sharing"
                    }))
                    .size(Size::Lg)
                    .weight(Weight::Bold),
                ),
        );
        if !ready {
            body = body.child(Label::new(tr("Turn on Keywave in each setting below. If Keywave isn’t listed, click + and select it in Applications.")));
        }
        for (name, detail, pane) in [
            (
                ACCESSIBILITY,
                "Receive keyboard and mouse input from paired computers.",
                "Accessibility",
            ),
            (
                INPUT_MONITORING,
                "Send your keyboard and mouse input to paired computers.",
                "ListenEvent",
            ),
        ] {
            let missing = r.permissions.iter().any(|issue| issue == name);
            let action: View = if missing {
                Button::new(tr("Open"))
                    .on_press(Message::OpenPrivacy(pane))
                    .key(pane)
                    .accessible_label(format!("{} {}", tr("Open"), tr(name)))
                    .icon(Icon::ExternalLink)
                    .intent(Intent::Primary)
                    .into()
            } else {
                Row::new()
                    .align(Align::Center)
                    .gap(XS)
                    .child(IconView::decorative(Icon::Check).intent(Intent::Primary))
                    .child(Label::caption(tr("Allowed")).color(ACCENT))
                    .into()
            };
            body = body.child(
                row()
                    .child(
                        group()
                            .gap(XS)
                            .child(Label::new(tr(name)).weight(Weight::Semibold))
                            .child(Label::caption(tr(detail)).color(FAINT)),
                    )
                    .child(action),
            );
        }
        if !ready {
            body = body.child(
                Label::caption(tr("If access doesn’t update, quit and reopen Keywave."))
                    .color(FAINT),
            );
        }
        body.into()
    }

    fn permission_status(&self) -> View {
        #[cfg(target_os = "macos")]
        if self.state.runtime.input_blocked || !self.state.runtime.permissions.is_empty() {
            return self.mac_access();
        }
        let ready = self.state.runtime.permissions.is_empty();
        #[cfg(target_os = "linux")]
        if !ready {
            return self.access.view(&self.state.runtime.permissions);
        }
        let (icon, intent) = if ready {
            (Icon::Check, Intent::Primary)
        } else {
            (Icon::Warning, Intent::Warning)
        };
        let mut body = group().gap(XS).child(section(tr("Input access")));
        if ready {
            body = body.child(Label::new(tr("No missing permissions detected.")));
        }
        for issue in &self.state.runtime.permissions {
            body = body.child(
                Label::new(tr(issue)).color(ColorRef::Intent(Intent::Warning, IntentSlot::Text)),
            );
        }
        row()
            .child(IconView::decorative(icon).size(Size::Lg).intent(intent))
            .child(body)
            .into()
    }

    pub(super) fn welcome(&self) -> Column<Message> {
        let name = group()
            .gap(XS)
            .child(
                TextField::new("computer-name", &self.draft.name)
                    .label(tr("Computer name"))
                    .max_len(crate::NAME_LIMIT)
                    .on_input(Message::Name),
            )
            .child(
                Label::caption(tr("Pick a name you’ll recognize on your other computers."))
                    .color(FAINT),
            );
        let details = group().gap(LG).child(self.language()).child(name).child(
            Checkbox::new("start-at-login", self.draft.start_at_login)
                .label(tr("Start Keywave at login"))
                .on_change(Message::StartAtLogin),
        );
        let mut page = group()
            .gap(LG)
            .align(Align::Center)
            .child(signal_heading(tr("Welcome to Keywave")))
            .child(shimmer(Surface::new().padding(Size::Lg).corner_radius(Size::Lg).child(details)))
            .child(self.access_card())
            .child(
                group().align(Align::Center).padding(XS).child(
                    Label::new(tr("People on this network can discover your name. Only computers you pair can share input."))
                        .align(TextAlign::Center),
                ),
            );
        if let Some(error) = self.error.as_ref().or(self.state.notice.as_ref()) {
            page = page.child(
                Label::new(notice(error))
                    .color(ColorRef::Intent(Intent::Warning, IntentSlot::Text)),
            );
        }
        page.child(
            page_button("Find computers")
                .key("finish-setup")
                .intent(Intent::Primary)
                .full_width(true)
                .icon(Icon::Search)
                .on_press(Message::Send(Command::Save(self.draft.clone()))),
        )
        .child(
            Label::caption(tr(
                "Open Keywave on your other computer, then choose Pair on both.",
            ))
            .align(TextAlign::Center)
            .color(FAINT),
        )
    }

    pub(super) fn search_advice(&self) -> View {
        let runtime = &self.state.runtime;
        let Some(issue) = runtime.discovery_issue else {
            return Label::caption(tr(
                "Leave both Discovery Keys empty or use the same key on both computers.",
            ))
            .color(FAINT)
            .into();
        };
        let text = if runtime.lan == Some(false) {
            "Join a private IPv4 network on both computers."
        } else {
            match issue {
                DiscoveryIssue::Silent => {
                    "No other Keywave announcements received. Check that both computers use the same network and allow local network access."
                }
                DiscoveryIssue::Unresolved => {
                    "Keywave found a service but couldn’t get its address. Check that your network allows Bonjour (mDNS)."
                }
                DiscoveryIssue::NoMatch => {
                    "Keywave received an announcement it couldn’t verify. Check the Discovery Key and version on both computers."
                }
                DiscoveryIssue::Unreachable => {
                    "Keywave found a match and is still trying to connect. Check that the firewall allows Keywave on your private network."
                }
            }
        };
        let hint = group().gap(SM).child(Label::new(tr(text)));
        #[cfg(target_os = "macos")]
        let hint = hint.child(
            page_soft("Local network", Message::OpenPrivacy("LocalNetwork"))
                .icon(Icon::ExternalLink)
                .full_width(true),
        );
        hint.into()
    }

    pub(super) fn diagnostics(&self) -> View {
        let r = &self.state.runtime;
        let mut body = group();
        if self.settings || r.paused || self.state.peers.iter().any(|p| p.online) {
            body = body.child(
                page_soft("Connection diagnostics", Message::Diagnostics)
                    .key("diagnostics")
                    .icon(if self.troubleshooting {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    })
                    .full_width(true),
            );
        }
        if self.troubleshooting || !r.permissions.is_empty() || r.incompatible {
            let network = row()
                .child(
                    IconView::decorative(Icon::Server)
                        .size(Size::Lg)
                        .intent(Intent::Primary),
                )
                .child(
                    group()
                        .gap(XS)
                        .child(section(tr("Local network")))
                        .child(Label::new(tr(match r.lan {
                            Some(true) => "Private IPv4 network detected.",
                            Some(false) => "Join a private IPv4 network on both computers.",
                            None => "Network status unavailable.",
                        })))
                        .child(Label::new(tr(if r.paused {
                            "Discovery stopped."
                        } else if r.private {
                            "Private discovery is running."
                        } else {
                            "Open discovery is running."
                        }))),
                );
            let mut facts = group()
                .gap(LG)
                .child(self.permission_status())
                .child(network);
            if r.incompatible {
                facts = facts.child(Label::new(tr("Another protocol version was advertised nearby. Update Keywave on every computer.")));
            }
            if r.discovery_issue.is_some()
                && !r.paused
                && !self.state.peers.iter().any(|p| p.online)
            {
                // Computers and Peers already show the hint above the button.
                if self.settings && self.tab == 4 {
                    facts = facts.child(self.search_advice());
                }
            } else {
                facts = facts.child(Label::new(tr("Check that Discovery Keys match. Allow Keywave through the firewall on private networks. VPNs and guest Wi-Fi can block discovery.")).color(FAINT));
            }
            for peer in self
                .state
                .peers
                .iter()
                .filter(|p| !self.settings && p.trusted && !p.online)
            {
                facts = facts.child(self.computer(peer));
            }
            if !r.paused {
                facts = facts
                    .child(
                        soft("Retry discovery", Message::Send(Command::Retry))
                            .icon(Icon::Refresh)
                            .intent(Intent::Primary)
                            .full_width(true),
                    )
                    .child(
                        Label::caption(tr("Reconnecting brings your keyboard and mouse home."))
                            .align(TextAlign::Center)
                            .color(FAINT),
                    );
            }
            body = body.child(shimmer(
                Surface::new()
                    .padding(Size::Lg)
                    .corner_radius(Size::Lg)
                    .child(facts),
            ));
        }
        body.into()
    }
}
