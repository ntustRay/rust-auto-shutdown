use chrono::{DateTime, Local};
use eframe::egui::{self, Color32, RichText, Stroke};
use rust_auto_shutdown::{
    MINIMUM_NOTICE, Mode, REMINDER_LEAD, Timer, format_remaining, schedule::ScheduledReminder,
    shutdown,
};
use std::time::{Duration, Instant};

const BLUE: Color32 = Color32::from_rgb(47, 89, 210);
const INK: Color32 = Color32::from_rgb(26, 38, 61);
const MUTED: Color32 = Color32::from_rgb(97, 111, 133);
const BACKGROUND: Color32 = Color32::from_rgb(242, 245, 250);
const LINE: Color32 = Color32::from_rgb(220, 227, 238);
const NAVY: Color32 = Color32::from_rgb(29, 47, 82);
#[cfg(windows)]
const SYSTEM_NOTICE_ERROR: &str = "Windows 系統通知暫未送出，可在此視窗操作倒數。";

pub fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("shutdown-notice")
}

#[derive(Clone, Copy)]
pub enum Action {
    Extend(Duration),
    Cancel,
}

/// 延後後保持普通視窗，等到能再次延後時才重新提醒。
#[derive(Default)]
pub struct WindowState {
    pub opened: bool,
    pub urgent: bool,
    first_shown: Option<Instant>,
    #[cfg(windows)]
    system_notice: Option<windows_notice::Notice>,
    #[cfg(windows)]
    next_notice_attempt: Option<Instant>,
}

impl WindowState {
    pub fn observe(&mut self, remaining: Duration, snooze_cooldown: Duration) -> bool {
        let urgent = remaining <= REMINDER_LEAD && snooze_cooldown.is_zero();
        let entered = urgent && !self.urgent;
        self.opened |= urgent;
        self.urgent = urgent;
        if !urgent {
            self.dismiss_system_notice();
        }
        entered
    }

    pub fn announce(
        &mut self,
        _frame: &eframe::Frame,
        _target: DateTime<Local>,
        _simulation: bool,
        _feedback: &mut String,
    ) {
        #[cfg(windows)]
        {
            let now = Instant::now();
            if !self.urgent
                || self.system_notice.is_some()
                || self.next_notice_attempt.is_some_and(|retry| now < retry)
            {
                return;
            }
            match windows_notice::Notice::show(_frame, _target, _simulation) {
                Ok(notice) => {
                    self.system_notice = Some(notice);
                    if _feedback == SYSTEM_NOTICE_ERROR {
                        _feedback.clear();
                    }
                }
                Err(()) => {
                    self.next_notice_attempt = Some(now + Duration::from_secs(2));
                    SYSTEM_NOTICE_ERROR.clone_into(_feedback);
                }
            }
        }
    }

    pub fn dismiss_system_notice(&mut self) {
        #[cfg(windows)]
        {
            self.system_notice = None;
            self.next_notice_attempt = None;
        }
    }

    pub fn mark_shown(&mut self, now: Instant) {
        self.first_shown.get_or_insert(now);
    }

    pub fn can_execute(&self, now: Instant) -> bool {
        self.first_shown
            .is_some_and(|shown| now.saturating_duration_since(shown) >= MINIMUM_NOTICE)
    }
}

// The notification service owns sound playback, including the user's sound and focus settings.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn announce_desktop_reminder(target: DateTime<Local>, simulation: bool) {
    let title = if simulation {
        "關機提醒 · 模擬模式"
    } else {
        "即將自動關機"
    };
    let body = format!("預定 {}，可在倒數視窗延後或取消。", target.format("%H:%M"));
    let mut command = desktop_notice_command(title, &body);
    // A missing or busy notification service must never delay the countdown UI.
    let _ = std::thread::Builder::new()
        .name("reminder-notice".into())
        .spawn(move || {
            let _ = command.output();
        });
}

#[cfg(target_os = "macos")]
fn desktop_notice_command(title: &str, body: &str) -> std::process::Command {
    let mut command = std::process::Command::new("/usr/bin/osascript");
    command.args([
        "-e",
        "on run argv",
        "-e",
        r#"display notification (item 2 of argv) with title (item 1 of argv) sound name "Glass""#,
        "-e",
        "end run",
        title,
        body,
    ]);
    command
}

#[cfg(target_os = "linux")]
fn desktop_notice_command(title: &str, body: &str) -> std::process::Command {
    let mut command = std::process::Command::new("/usr/bin/busctl");
    command.args([
        "--user",
        "--timeout=3s",
        "--",
        "call",
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        "susssasa{sv}i",
        crate::APP_NAME,
        "0",
        "dialog-information",
        title,
        body,
        "0",
        "1",
        "sound-name",
        "s",
        "dialog-information",
        "-1",
    ]);
    command
}

#[cfg(windows)]
mod windows_notice {
    use chrono::{DateTime, Local};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::{
        Shell::{
            NIF_ICON, NIF_INFO, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_ADD,
            NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
            Shell_NotifyIconW,
        },
        WindowsAndMessaging::{IDI_INFORMATION, LoadIconW},
    };

    pub struct Notice(NOTIFYICONDATAW);

    impl Notice {
        pub fn show(
            frame: &eframe::Frame,
            target: DateTime<Local>,
            simulation: bool,
        ) -> Result<Self, ()> {
            let handle = frame.window_handle().map_err(|_| ())?;
            let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return Err(());
            };
            // 使用目前視窗的 HWND 與 Windows 共用圖示，不需要額外安裝或註冊應用程式。
            let data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: handle.hwnd.get() as _,
                uID: 1,
                uFlags: NIF_ICON | NIF_TIP | NIF_SHOWTIP,
                hIcon: unsafe { LoadIconW(std::ptr::null_mut(), IDI_INFORMATION) },
                szTip: wide_text(crate::APP_NAME),
                ..Default::default()
            };
            if data.hIcon.is_null() || unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
                return Err(());
            }

            let mut notice = Self(data);
            let data = &mut notice.0;
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            // 舊版 Shell 若拒絕設定版本，仍可嘗試發送提醒。
            unsafe { Shell_NotifyIconW(NIM_SETVERSION, data) };
            data.uFlags = NIF_INFO;
            data.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
            data.szInfoTitle = wide_text(crate::APP_NAME);
            data.szInfo = wide_text(&format!(
                "{} {}。{}",
                target.format("%H:%M:%S"),
                if simulation {
                    "模擬關機"
                } else {
                    "將自動關機"
                },
                if simulation {
                    "可在倒數視窗延後或取消。"
                } else {
                    "請儲存工作，或在倒數視窗延後與取消。"
                },
            ));
            if unsafe { Shell_NotifyIconW(NIM_MODIFY, data) } == 0 {
                return Err(());
            }
            Ok(notice)
        }
    }

    impl Drop for Notice {
        fn drop(&mut self) {
            unsafe { Shell_NotifyIconW(NIM_DELETE, &self.0) };
        }
    }

    fn wide_text<const N: usize>(value: &str) -> [u16; N] {
        let mut buffer = [0; N];
        for (slot, unit) in buffer[..N - 1].iter_mut().zip(value.encode_utf16()) {
            *slot = unit;
        }
        buffer
    }
}

pub struct TerminalNotice {
    pub title: String,
    pub message: String,
}

impl TerminalNotice {
    pub fn new(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
        }
    }
}

pub fn draw_terminal(ctx: &egui::Context, notice: &TerminalNotice) -> bool {
    if ctx.input(|i| i.viewport().close_requested()) {
        return true;
    }
    let mut close = false;
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(24))
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.label(RichText::new(&notice.title).size(25.0).strong().color(INK));
                ui.add_space(12.0);
                egui::Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(18)
                    .corner_radius(12)
                    .stroke(Stroke::new(1.0_f32, LINE))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(&notice.message).size(16.0).color(INK));
                    });
                ui.add_space(12.0);
                ui.label(
                    RichText::new("此視窗不會重試關機。")
                        .size(14.0)
                        .color(MUTED),
                );
                if ui
                    .add_sized(
                        [ui.available_width(), 46.0],
                        egui::Button::new(
                            RichText::new("關閉通知").size(17.0).color(Color32::WHITE),
                        )
                        .fill(BLUE)
                        .corner_radius(9),
                    )
                    .clicked()
                {
                    close = true;
                }
            });
        });
    close
}

pub fn builder(urgent: bool) -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title(format!("{} · 關機倒數", crate::APP_NAME))
        .with_inner_size([560.0, 530.0])
        .with_min_inner_size([560.0, 530.0])
        .with_resizable(false)
        .with_close_button(false)
        .with_minimize_button(true)
        .with_active(false)
        .with_window_level(if urgent {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        })
}

pub fn request_attention(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
        egui::WindowLevel::AlwaysOnTop,
    ));
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
        egui::UserAttentionType::Critical,
    ));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

pub fn draw(
    ctx: &egui::Context,
    remaining: Duration,
    target: DateTime<Local>,
    simulation: bool,
    feedback: &str,
    snooze_cooldown: Duration,
) -> Option<Action> {
    if ctx.input(|i| i.viewport().close_requested()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
    }
    let mut action = None;
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(24))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(10.0, 12.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if simulation {
                        "關機提醒 · 模擬模式"
                    } else {
                        "即將自動關機"
                    })
                    .size(25.0)
                    .strong()
                    .color(INK),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(RichText::new("最小化").size(14.0)).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                });
            });
            ui.label(
                RichText::new(if simulation {
                    "這次只測試倒數，不會關閉電腦。"
                } else {
                    "請先儲存工作，或延後這次關機。"
                })
                .size(16.0)
                .color(MUTED),
            );
            egui::Frame::new()
                .fill(NAVY)
                .corner_radius(14)
                .inner_margin(18)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("剩餘時間")
                                .size(14.0)
                                .color(Color32::from_rgb(194, 207, 231)),
                        );
                        ui.label(
                            RichText::new(format_remaining(remaining))
                                .monospace()
                                .size(52.0)
                                .color(Color32::WHITE),
                        );
                        ui.label(
                            RichText::new(format!("預定 {}", target.format("%m/%d %H:%M:%S")))
                                .size(16.0)
                                .color(Color32::from_rgb(213, 224, 244)),
                        );
                    });
                });
            ui.add_enabled_ui(snooze_cooldown.is_zero(), |ui| {
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 10.0) / 2.0;
                    for minutes in [10, 30] {
                        if ui
                            .add_sized(
                                [width, 48.0],
                                egui::Button::new(
                                    RichText::new(format!("延後 {minutes} 分鐘"))
                                        .size(17.0)
                                        .color(BLUE),
                                )
                                .fill(Color32::WHITE)
                                .stroke(Stroke::new(1.0_f32, LINE))
                                .corner_radius(9),
                            )
                            .clicked()
                        {
                            action = Some(Action::Extend(Duration::from_secs(minutes * 60)));
                        }
                    }
                });
            });
            if ui
                .add_sized(
                    [ui.available_width(), 46.0],
                    egui::Button::new(
                        RichText::new("取消本次關機")
                            .size(17.0)
                            .color(Color32::WHITE),
                    )
                    .fill(BLUE)
                    .corner_radius(9),
                )
                .clicked()
            {
                action = Some(Action::Cancel);
            }
            if !snooze_cooldown.is_zero() {
                ui.label(
                    RichText::new(format!(
                        "還要等 {} 才能再次延後。",
                        format_remaining(snooze_cooldown)
                    ))
                    .size(14.0)
                    .color(MUTED),
                );
            }
            ui.label(
                RichText::new(
                    "延後會累加到目前預定時間。\n最小化後會繼續倒數。請按「取消本次關機」停止倒數。",
                )
                .size(14.0)
                .color(MUTED),
            );
            if !feedback.is_empty() {
                ui.label(RichText::new(feedback).size(14.0).color(INK));
            }
        });
    ctx.request_repaint_after(Duration::from_millis(200));
    action
}

pub fn run_weekly(session: ScheduledReminder, immediate: bool) -> eframe::Result {
    let duration = session
        .target
        .signed_duration_since(Local::now())
        .to_std()
        .unwrap_or(Duration::from_millis(1));
    let mode = if session.simulation {
        Mode::Simulation
    } else {
        Mode::Shutdown
    };
    let mut timer = Timer::default();
    timer
        .start(Instant::now(), duration.max(Duration::from_millis(1)), mode)
        .map_err(|error| eframe::Error::AppCreation(error.into()))?;
    eframe::run_native(
        crate::APP_NAME,
        eframe::NativeOptions {
            viewport: builder(true).with_active(true),
            renderer: eframe::Renderer::Glow,
            ..Default::default()
        },
        Box::new(move |cc| {
            crate::app::configure_theme(&cc.egui_ctx);
            Ok(Box::new(WeeklyNotification {
                session: Some(session),
                timer,
                state: WindowState::default(),
                feedback: String::new(),
                terminal: None,
                immediate,
            }))
        }),
    )
}

struct WeeklyNotification {
    session: Option<ScheduledReminder>,
    timer: Timer,
    state: WindowState,
    feedback: String,
    terminal: Option<TerminalNotice>,
    immediate: bool,
}

impl WeeklyNotification {
    fn show_terminal(&mut self, ctx: &egui::Context, notice: TerminalNotice) {
        self.terminal = Some(notice);
        ctx.send_viewport_cmd(egui::ViewportCommand::EnableButtons {
            close: true,
            minimized: true,
            maximize: false,
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
            egui::WindowLevel::Normal,
        ));
        ctx.request_repaint();
    }
}

impl eframe::App for WeeklyNotification {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(notice) = &self.terminal {
            if draw_terminal(ctx, notice) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        let Some(session) = self.session.as_mut() else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        let now = Instant::now();
        let mut remaining = self.timer.remaining(now).unwrap_or_default();
        if std::mem::take(&mut self.immediate) {
            // 自首幀給足操作時間，另留一秒給實際呈現，不改每週排程。
            let minimum = MINIMUM_NOTICE + Duration::from_secs(1);
            if let Some(extra) = minimum.checked_sub(remaining)
                && !extra.is_zero()
            {
                match self.timer.extend(now, extra) {
                    Ok(adjusted) => {
                        remaining = adjusted;
                        session.target = Local::now() + chrono::Duration::seconds(31);
                        self.feedback = "本次保留至少 30 秒供你延後或取消。".into();
                    }
                    Err(error) => {
                        self.timer.cancel();
                        let error = match session.cancel() {
                            Ok(()) => error,
                            Err(record_error) => format!("{error}\n紀錄也未能保存：{record_error}"),
                        };
                        self.session = None;
                        self.show_terminal(ctx, TerminalNotice::new("本次已取消", error));
                        return;
                    }
                }
            }
        }
        let snooze_cooldown = self.timer.snooze_cooldown(now);
        if self.state.observe(remaining, snooze_cooldown) {
            request_attention(ctx);
        }
        self.state.announce(
            frame,
            session.target,
            session.simulation,
            &mut self.feedback,
        );
        let action = draw(
            ctx,
            remaining,
            session.target,
            session.simulation,
            &self.feedback,
            snooze_cooldown,
        );
        self.state.mark_shown(Instant::now());
        match action {
            Some(Action::Cancel) => {
                self.timer.cancel();
                self.state.dismiss_system_notice();
                let result = session.cancel();
                self.session = None;
                match result {
                    Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Err(error) => {
                        self.show_terminal(
                            ctx,
                            TerminalNotice::new("本次已取消，紀錄未保存", error),
                        );
                    }
                }
                return;
            }
            Some(Action::Extend(extra)) => {
                let now = Instant::now();
                match self.timer.snooze(now, extra) {
                    Ok(remaining) => {
                        session.target = Local::now()
                            + chrono::Duration::from_std(remaining).unwrap_or_default();
                        self.feedback = format!(
                            "已延後 {} 分鐘，本次預定 {}。",
                            extra.as_secs() / 60,
                            session.target.format("%H:%M")
                        );
                        self.state
                            .observe(remaining, self.timer.snooze_cooldown(now));
                        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                            egui::WindowLevel::Normal,
                        ));
                    }
                    Err(error) => self.feedback = error,
                }
            }
            None => {}
        }
        if self.timer.remaining(Instant::now()) == Some(Duration::ZERO)
            && !self.state.can_execute(Instant::now())
        {
            self.timer.cancel();
            self.state.dismiss_system_notice();
            let result = session.cancel();
            self.session = None;
            let message = match result {
                Ok(()) => {
                    "通知未能及時顯示，沒有足夠的操作時間，因此已取消本次。請重新設定。".into()
                }
                Err(error) => format!("通知未能及時顯示，已取消本次；紀錄未保存：{error}"),
            };
            self.show_terminal(ctx, TerminalNotice::new("本次已取消", message));
            return;
        }
        if let Some(result) = self.timer.poll(Instant::now(), shutdown::execute) {
            self.state.dismiss_system_notice();
            let execution = result.map(|_| ());
            let recorded = session.finish(execution.clone());
            let title = if execution.is_err() {
                "本次關機失敗"
            } else if session.simulation {
                "模擬完成，紀錄未保存"
            } else {
                "關機要求已送出，紀錄未保存"
            };
            let error = match (execution, recorded) {
                (Err(error), Err(record_error)) => {
                    Some(format!("{error}\n紀錄也未能保存：{record_error}"))
                }
                (Err(error), Ok(())) | (Ok(()), Err(error)) => Some(error),
                (Ok(()), Ok(())) => None,
            };
            self.session = None;
            if let Some(error) = error {
                self.show_terminal(ctx, TerminalNotice::new(title, error));
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminder_can_be_minimized_at_both_window_levels() {
        let urgent = builder(true);
        let deferred = builder(false);
        assert_eq!(urgent.minimize_button, Some(true));
        assert_eq!(deferred.minimize_button, Some(true));
        assert_eq!(urgent.window_level, Some(egui::WindowLevel::AlwaysOnTop));
        assert_eq!(deferred.window_level, Some(egui::WindowLevel::Normal));
        assert_eq!(urgent.active, deferred.active);
    }

    #[test]
    fn reminder_reappears_after_each_extension_without_early_attention() {
        let mut state = WindowState::default();
        assert!(!state.observe(Duration::from_secs(301), Duration::ZERO));
        assert!(!state.opened);
        assert!(state.observe(REMINDER_LEAD, Duration::ZERO));
        assert!(!state.observe(Duration::from_secs(299), Duration::ZERO));
        assert!(!state.observe(Duration::from_secs(899), Duration::from_secs(600)));
        assert!(state.opened);
        assert!(!state.urgent);
        assert!(!state.observe(REMINDER_LEAD, Duration::from_secs(1)));
        assert!(state.observe(Duration::from_secs(299), Duration::ZERO));
        assert!(!state.observe(Duration::from_secs(298), Duration::ZERO));
    }

    #[test]
    fn deadline_cannot_execute_without_thirty_seconds_of_notice() {
        let now = Instant::now();
        let mut state = WindowState::default();
        assert!(!state.can_execute(now));
        state.mark_shown(now);
        assert!(!state.can_execute(now + Duration::from_secs(29)));
        state.mark_shown(now + Duration::from_secs(20));
        assert!(state.can_execute(now + Duration::from_secs(30)));
    }

    #[test]
    fn window_close_requests_do_not_cancel_the_countdown() {
        let viewport = builder(true);
        assert_eq!(viewport.close_button, Some(false));
        assert_eq!(viewport.minimize_button, Some(true));

        let ctx = egui::Context::default();
        let mut input = input(1.0, 0, Vec::new());
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let output = ctx.run(input, |ctx| {
            assert!(draw(ctx, REMINDER_LEAD, Local::now(), true, "", Duration::ZERO).is_none());
        });
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose)
        );
    }

    #[test]
    fn minimizing_reminder_preserves_a_ten_minute_simulation() {
        let now = Instant::now();
        let duration = Duration::from_secs(600);
        let mut timer = Timer::default();
        timer.start(now, duration, Mode::Simulation).unwrap();
        let mut state = WindowState::default();
        assert!(!state.observe(timer.remaining(now).unwrap(), Duration::ZERO));
        let reminder_at = now + REMINDER_LEAD;
        assert!(state.observe(timer.remaining(reminder_at).unwrap(), Duration::ZERO));
        state.mark_shown(reminder_at);

        let ctx = egui::Context::default();
        crate::app::configure_theme(&ctx);
        let target = Local::now() + chrono::Duration::minutes(5);
        let render = |ctx: &egui::Context| {
            assert!(draw(ctx, REMINDER_LEAD, target, true, "", Duration::ZERO).is_none());
        };
        let _ = ctx.run(input(1.0, 0, Vec::new()), render);
        let output = ctx.run(input(1.0, 1, Vec::new()), render);
        let position = painted_text(&output)
            .into_iter()
            .find(|text| text.value == "最小化")
            .expect("minimize button must be visible")
            .bounds
            .center();
        let mut minimized = false;
        for (frame, pressed) in [(2, true), (3, false)] {
            let output = ctx.run(
                input(
                    1.0,
                    frame,
                    vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                ),
                render,
            );
            minimized |= output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::Minimized(true));
        }
        assert!(minimized);
        assert!(state.urgent);
        let unexpected_shutdown = || panic!("simulation must never execute a shutdown command");
        assert!(
            timer
                .poll(now + duration - Duration::from_secs(1), unexpected_shutdown)
                .is_none()
        );
        assert!(state.can_execute(now + duration));
        assert!(
            timer
                .poll(now + duration, unexpected_shutdown)
                .unwrap()
                .is_ok()
        );
    }

    struct PaintedText {
        value: String,
        bounds: egui::Rect,
        clip: egui::Rect,
        elided: bool,
    }

    fn viewport() -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(560.0, 530.0))
    }

    fn input(scale: f32, frame: usize, events: Vec<egui::Event>) -> egui::RawInput {
        let mut input = egui::RawInput {
            screen_rect: Some(viewport()),
            time: Some(frame as f64 / 60.0),
            events,
            ..Default::default()
        };
        let info = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        info.native_pixels_per_point = Some(scale);
        info.inner_rect = Some(viewport());
        input
    }

    fn collect_text(shape: &egui::epaint::Shape, clip: egui::Rect, texts: &mut Vec<PaintedText>) {
        match shape {
            egui::epaint::Shape::Text(shape) => texts.push(PaintedText {
                value: shape.galley.job.text.clone(),
                bounds: shape.visual_bounding_rect(),
                clip,
                elided: shape.galley.elided,
            }),
            egui::epaint::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_text(shape, clip, texts);
                }
            }
            _ => {}
        }
    }

    fn painted_text(output: &egui::FullOutput) -> Vec<PaintedText> {
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, clipped.clip_rect, &mut texts);
        }
        texts
    }

    fn assert_horizontal_bounds(texts: &[PaintedText], scale: f32) {
        let tolerance = 2.0 / scale;
        for text in texts {
            assert!(
                !text.elided,
                "text was truncated at scale {scale}: {}",
                text.value
            );
            if !text.bounds.is_positive() {
                continue;
            }
            assert!(
                text.bounds.left() >= viewport().left() - tolerance
                    && text.bounds.right() <= viewport().right() + tolerance
                    && text.bounds.left() >= text.clip.left() - tolerance
                    && text.bounds.right() <= text.clip.right() + tolerance,
                "text overflows horizontally at scale {scale}: {:?}, bounds {:?}, clip {:?}",
                text.value,
                text.bounds,
                text.clip
            );
        }
    }

    fn fully_visible(text: &PaintedText, scale: f32) -> bool {
        let tolerance = 2.0 / scale;
        viewport().expand(tolerance).contains_rect(text.bounds)
            && text.clip.expand(tolerance).contains_rect(text.bounds)
    }

    #[test]
    fn snooze_cooldown_blocks_both_buttons_and_keeps_cancel_available() {
        let target = Local::now() + chrono::Duration::minutes(5);
        let remaining = REMINDER_LEAD;
        let locked = Duration::from_secs(1);
        for (label, cooldown, extension_minutes) in [
            ("延後 10 分鐘", locked, None),
            ("延後 30 分鐘", locked, None),
            ("取消本次關機", locked, None),
            ("延後 10 分鐘", Duration::ZERO, Some(10)),
            ("延後 30 分鐘", Duration::ZERO, Some(30)),
        ] {
            let ctx = egui::Context::default();
            crate::app::configure_theme(&ctx);
            let action = std::cell::Cell::new(None);
            let render = |ctx: &egui::Context| {
                action.set(draw(ctx, remaining, target, true, "", cooldown));
            };
            let _ = ctx.run(input(1.0, 0, Vec::new()), render);
            let output = ctx.run(input(1.0, 1, Vec::new()), render);
            let pos = painted_text(&output)
                .into_iter()
                .find(|text| text.value == label)
                .expect("button must be visible")
                .bounds
                .center();
            for (frame, pressed) in [(2, true), (3, false)] {
                let _ = ctx.run(
                    input(
                        1.0,
                        frame,
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    ),
                    render,
                );
            }
            if label == "取消本次關機" {
                assert!(matches!(action.get(), Some(Action::Cancel)));
            } else if let Some(minutes) = extension_minutes {
                assert!(matches!(
                    action.get(),
                    Some(Action::Extend(extra)) if extra == Duration::from_secs(minutes * 60)
                ));
            } else {
                assert!(action.get().is_none(), "{label} responded during cooldown");
            }
        }
    }

    // These are headless egui layout/paint checks at native pixel ratios, not OS DPI tests.
    #[test]
    fn notification_text_and_actions_fit_the_actual_painted_viewport_at_three_scales() {
        for scale in [1.0_f32, 1.25, 1.5] {
            let ctx = egui::Context::default();
            crate::app::configure_theme(&ctx);
            let target = Local::now() + chrono::Duration::minutes(15);
            for (case, simulation, feedback, cooldown) in [
                (0, true, "", Duration::ZERO),
                (1, false, "", Duration::ZERO),
                (
                    2,
                    true,
                    "已延後 30 分鐘，本次預定 00:20。",
                    Duration::from_secs(599),
                ),
                (3, false, "延長後的剩餘時間不得超過 7 天。", Duration::ZERO),
            ] {
                let render = |ctx: &egui::Context| {
                    let _ = draw(
                        ctx,
                        Duration::from_secs(899),
                        target,
                        simulation,
                        feedback,
                        cooldown,
                    );
                };
                let _ = ctx.run(input(scale, case * 2, Vec::new()), render);
                let output = ctx.run(input(scale, case * 2 + 1, Vec::new()), render);
                assert!((output.pixels_per_point - scale).abs() < f32::EPSILON);
                let texts = painted_text(&output);
                assert_horizontal_bounds(&texts, scale);
                for text in &texts {
                    assert!(
                        fully_visible(text, scale),
                        "text is clipped vertically at scale {scale}: {:?}, bounds {:?}, clip {:?}",
                        text.value,
                        text.bounds,
                        text.clip
                    );
                }
                for action in ["最小化", "延後 10 分鐘", "延後 30 分鐘", "取消本次關機"]
                {
                    assert!(
                        texts.iter().any(|text| text.value == action),
                        "missing {action}"
                    );
                }
                if !feedback.is_empty() {
                    assert!(texts.iter().any(|text| text.value == feedback));
                }
                assert_eq!(
                    texts
                        .iter()
                        .any(|text| text.value == "還要等 00:09:59 才能再次延後。"),
                    !cooldown.is_zero(),
                );
            }
            #[cfg(windows)]
            if std::env::var_os("SystemRoot").is_some_and(|root| {
                std::path::PathBuf::from(root)
                    .join("Fonts/msjh.ttc")
                    .exists()
            }) {
                assert!(ctx.fonts_mut(|fonts| {
                    fonts.has_glyphs(&egui::FontId::proportional(16.0), "關機通知延後取消")
                }));
            }
        }
    }

    #[test]
    fn long_terminal_errors_can_scroll_to_a_visible_and_working_close_button() {
        for scale in [1.0_f32, 1.25, 1.5] {
            let ctx = egui::Context::default();
            crate::app::configure_theme(&ctx);
            let notice = TerminalNotice::new(
                "本次已取消，紀錄未保存",
                "Windows 無法保存執行紀錄。請確認目前使用者具有資料夾的寫入權限；本次已取消，不會重試關機。\n".repeat(45),
            );
            let _ = ctx.run(input(scale, 0, Vec::new()), |ctx| {
                draw_terminal(ctx, &notice);
            });
            let output = ctx.run(input(scale, 1, Vec::new()), |ctx| {
                draw_terminal(ctx, &notice);
            });
            let texts = painted_text(&output);
            assert_horizontal_bounds(&texts, scale);
            assert!(texts.iter().any(|text| text.value == notice.message));

            let mut output = ctx.run(
                input(
                    scale,
                    2,
                    vec![
                        egui::Event::PointerMoved(egui::pos2(200.0, 250.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -100_000.0),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                ),
                |ctx| {
                    draw_terminal(ctx, &notice);
                },
            );
            for frame in 3..15 {
                output = ctx.run(input(scale, frame, Vec::new()), |ctx| {
                    draw_terminal(ctx, &notice);
                });
            }
            let texts = painted_text(&output);
            assert_horizontal_bounds(&texts, scale);
            let close = texts
                .iter()
                .find(|text| text.value == "關閉通知")
                .expect("close action must be painted after scrolling to the end");
            assert!(
                fully_visible(close, scale),
                "close button is clipped at scale {scale}"
            );
            let position = close.bounds.center();
            let mut closed = false;
            for (frame, pressed) in [(15, true), (16, false)] {
                let _ = ctx.run(
                    input(
                        scale,
                        frame,
                        vec![
                            egui::Event::PointerMoved(position),
                            egui::Event::PointerButton {
                                pos: position,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    ),
                    |ctx| {
                        closed |= draw_terminal(ctx, &notice);
                    },
                );
            }
            assert!(
                closed,
                "visible close button did not accept input at scale {scale}"
            );
        }
    }

    fn luminance(color: Color32) -> f64 {
        let linear = |component: u8| {
            let value = f64::from(component) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        linear(color.r()) * 0.2126 + linear(color.g()) * 0.7152 + linear(color.b()) * 0.0722
    }

    fn contrast(foreground: Color32, background: Color32) -> f64 {
        let a = luminance(foreground);
        let b = luminance(background);
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn primary_text_palette_meets_wcag_contrast_thresholds() {
        let ctx = egui::Context::default();
        crate::app::configure_theme(&ctx);
        let style = ctx.style();
        let body = style.visuals.override_text_color.unwrap();
        let action = style.visuals.selection.bg_fill;
        for (name, foreground, background) in [
            ("main body on panel", body, Color32::WHITE),
            ("main body on background", body, BACKGROUND),
            ("caption on panel", MUTED, Color32::WHITE),
            ("caption on background", MUTED, BACKGROUND),
            ("primary action", Color32::WHITE, action),
            ("secondary action", BLUE, Color32::WHITE),
            ("countdown caption", Color32::from_rgb(194, 207, 231), NAVY),
            ("countdown target", Color32::from_rgb(213, 224, 244), NAVY),
        ] {
            assert!(
                contrast(foreground, background) >= 4.5,
                "{name} contrast is below 4.5"
            );
        }
        assert!(
            contrast(Color32::WHITE, NAVY) >= 3.0,
            "large countdown contrast is below 3"
        );
    }
}
