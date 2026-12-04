#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use doom_meter_setup::{self as setup, Agent, AgentState, Level, Options, Scope};
use eframe::egui::{self, Color32, RichText};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

// 配色：近黑底、骨白字、血红强调。
const BG: Color32 = Color32::from_rgb(0x12, 0x11, 0x10);
const CARD: Color32 = Color32::from_rgb(0x1c, 0x1a, 0x18);
const CARD_HOVER: Color32 = Color32::from_rgb(0x24, 0x21, 0x1e);
const CARD_SELECTED: Color32 = Color32::from_rgb(0x2b, 0x18, 0x15);
const LINE: Color32 = Color32::from_rgb(0x33, 0x2e, 0x29);
const LINE_HOVER: Color32 = Color32::from_rgb(0x49, 0x41, 0x39);
const BONE: Color32 = Color32::from_rgb(0xe8, 0xdf, 0xcd);
const DIM: Color32 = Color32::from_rgb(0xb5, 0xac, 0x9d);
const MUTED: Color32 = Color32::from_rgb(0x80, 0x77, 0x6a);
const ACCENT: Color32 = Color32::from_rgb(0xd4, 0x53, 0x3c);
const BLOOD: Color32 = Color32::from_rgb(0xa8, 0x2b, 0x20);
const OK: Color32 = Color32::from_rgb(0x8f, 0xb0, 0x6a);
const WARN: Color32 = Color32::from_rgb(0xd3, 0xa0, 0x3f);

const CARD_HEIGHT: f32 = 64.0;

fn main() -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([640.0, 500.0])
        .with_min_inner_size([560.0, 430.0])
        .with_title("用户彻底怒了 · 安装工具");
    let native = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "doom-meter-setup-gui",
        native,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

#[derive(Clone, Copy)]
enum Action {
    Install,
    Launch,
    Uninstall,
    Status,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Action::Install => "安装",
            Action::Launch => "启动挂件",
            Action::Uninstall => "卸载全部",
            Action::Status => "检查状态",
        }
    }
}

struct App {
    selected: [bool; 3],
    scope: Scope,
    project: String,
    states: [AgentState; 3],
    logs: Vec<(Level, String)>,
    widget: setup::WidgetStatus,
    last_poll: Instant,
    confirm_uninstall: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_fonts(&cc.egui_ctx);
        install_style(&cc.egui_ctx);

        let detected = setup::detect_project_root().ok();
        let project = detected
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();

        let mut app = Self {
            selected: [true, false, false],
            scope: Scope::Global,
            project,
            states: [AgentState::default(); 3],
            logs: Vec::new(),
            widget: setup::widget_status(),
            last_poll: Instant::now(),
            confirm_uninstall: false,
        };
        app.refresh_states();
        app.intro();
        app
    }

    fn refresh_states(&mut self) {
        for (index, agent) in Agent::ALL.iter().enumerate() {
            self.states[index] = setup::inspect(*agent).unwrap_or_default();
        }
    }

    fn intro(&mut self) {
        self.logs.push((
            Level::Info,
            "就绪。安装写入所选客户端（Trae / DeepSeek Harness）的配置，启动直接拉起挂件，卸载会停掉挂件并清空本地数据。".to_string(),
        ));
        if self.project.is_empty() {
            self.logs.push((
                Level::Warn,
                "没有自动找到项目根目录，请在「项目路径」里手动填写（需含 app-rust 构建或 dist\\mcp\\server.js）。"
                    .to_string(),
            ));
        } else {
            self.logs
                .push((Level::Info, format!("项目：{}", self.project.trim())));
        }
        for (index, agent) in Agent::ALL.iter().enumerate() {
            let state = self.states[index];
            if state.detected {
                self.logs
                    .push((Level::Info, format!("{}：已检测到客户端", agent.display())));
            } else {
                self.logs.push((
                    Level::Warn,
                    format!(
                        "{}：未检测到客户端目录，需要先启动一次该客户端",
                        agent.display()
                    ),
                ));
            }
        }
    }

    fn options(&self) -> Options {
        let path = self.project.trim();
        let agents: Vec<Agent> = Agent::ALL
            .iter()
            .enumerate()
            .filter(|(index, _)| self.selected[*index])
            .map(|(_, agent)| *agent)
            .collect();
        Options {
            project: if path.is_empty() {
                None
            } else {
                Some(PathBuf::from(path))
            },
            scope: self.scope,
            dry_run: false,
            agents: Some(agents),
        }
    }

    fn act(&mut self, action: Action) {
        self.logs
            .push((Level::Info, format!("—— {} ——", action.label())));

        let options = self.options();
        let mut lines: Vec<(Level, String)> = Vec::new();
        let result = {
            let mut sink = |level: Level, text: String| lines.push((level, text));
            match action {
                Action::Install => setup::install(&options, &mut sink),
                Action::Launch => setup::launch(&options, &mut sink),
                Action::Uninstall => setup::uninstall_all(&options, &mut sink),
                Action::Status => setup::status(options.project.as_deref(), &mut sink),
            }
        };
        self.logs.append(&mut lines);

        match result {
            Ok(()) => match action {
                Action::Install => self
                    .logs
                    .push((Level::Ok, "安装流程结束，重启客户端后生效。".to_string())),
                Action::Launch => {
                    self.widget = setup::widget_status();
                }
                Action::Uninstall => self.logs.push((
                    Level::Ok,
                    "已卸载：配置、挂件进程与本地数据都已清理。".to_string(),
                )),
                Action::Status => {}
            },
            Err(message) => self.logs.push((Level::Error, format!("失败：{message}"))),
        }

        self.refresh_states();
    }

    fn header(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(38.0, 38.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, egui::CornerRadius::same(2), BLOOD);
            // 左上亮边、右下暗边：与挂件的金属斜面一致
            let bevel_hi = egui::Stroke::new(1.0, ACCENT);
            let bevel_lo = egui::Stroke::new(1.0, Color32::from_rgb(0x5a, 0x14, 0x10));
            painter.line_segment(
                [rect.left_top(), egui::pos2(rect.right(), rect.top())],
                bevel_hi,
            );
            painter.line_segment(
                [rect.left_top(), egui::pos2(rect.left(), rect.bottom())],
                bevel_hi,
            );
            painter.line_segment(
                [
                    egui::pos2(rect.left(), rect.bottom()),
                    rect.right_bottom(),
                ],
                bevel_lo,
            );
            painter.line_segment(
                [
                    egui::pos2(rect.right(), rect.top()),
                    rect.right_bottom(),
                ],
                bevel_lo,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "怒",
                egui::FontId::proportional(22.0),
                BONE,
            );

            ui.add_space(11.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("用户彻底怒了")
                        .size(19.0)
                        .strong()
                        .color(BONE),
                );
                ui.label(
                    RichText::new("Trae / dsh 配置 + 挂件启动器")
                        .size(11.0)
                        .color(MUTED),
                );
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.widget.running {
                    let text = match self.widget.anger {
                        Some(anger) => format!("挂件运行中 · {anger} {}", self.widget.tier),
                        None => "挂件运行中".to_string(),
                    };
                    chip(ui, &text, OK);
                } else {
                    chip(ui, "挂件未运行", MUTED);
                }
            });
        });
    }

    fn clients(&mut self, ui: &mut egui::Ui) {
        let all_selected = self.selected.iter().all(|value| *value);
        let mut select_all = false;
        let mut clear_all = false;

        ui.horizontal(|ui| {
            ui.label(RichText::new("安装到").size(11.5).strong().color(ACCENT));
            ui.label(RichText::new("可多选").size(10.5).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(link_button(if all_selected { "清空" } else { "全选" }))
                    .clicked()
                {
                    if all_selected {
                        clear_all = true;
                    } else {
                        select_all = true;
                    }
                }
            });
        });
        ui.add_space(3.0);

        let spacing = ui.spacing().item_spacing.x;
        let width = ((ui.available_width() - spacing * 2.0) / 3.0).floor();
        let mut toggled: Option<usize> = None;

        ui.horizontal(|ui| {
            for (index, agent) in Agent::ALL.iter().enumerate() {
                let agent = *agent;
                let state = self.states[index];
                let selected = self.selected[index];
                if choice_card(ui, width, selected, |ui| {
                    ui.horizontal(|ui| {
                        check_box(ui, selected);
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(agent.display())
                                .size(12.0)
                                .color(if selected { BONE } else { DIM }),
                        );
                    });
                    ui.add_space(2.0);
                    if state.detected {
                        ui.label(RichText::new("客户端已就绪").size(10.0).color(MUTED));
                        ui.label(
                            RichText::new(agent_summary(agent, state))
                                .size(10.0)
                                .color(agent_color(state)),
                        );
                    } else {
                        ui.label(RichText::new("未检测到客户端").size(10.0).color(WARN));
                        ui.label(RichText::new("需先启动一次").size(10.0).color(MUTED));
                    }
                }) {
                    toggled = Some(index);
                }
            }
        });

        if let Some(index) = toggled {
            self.selected[index] = !self.selected[index];
        }
        if select_all {
            self.selected = [true; 3];
        }
        if clear_all {
            self.selected = [false; 3];
        }
    }

    fn scope_section(&mut self, ui: &mut egui::Ui) {
        section_label(ui, "Hook 范围", "决定 hooks.json 写到哪里");

        let mut redo_detect = false;
        ui.horizontal(|ui| {
            let hint = match self.scope {
                Scope::Global => "%USERPROFILE%\\.trae-cn\\hooks.json",
                Scope::Project => "<项目>\\.trae\\hooks.json",
            };
            if pill(ui, self.scope == Scope::Global, "全局（所有工作区）").clicked() {
                self.scope = Scope::Global;
            }
            if pill(ui, self.scope == Scope::Project, "只当前项目").clicked() {
                self.scope = Scope::Project;
            }
            ui.add_space(6.0);
            ui.label(RichText::new(hint).size(10.0).color(MUTED));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("自动检测路径").size(10.5).color(ACCENT))
                            .fill(Color32::TRANSPARENT)
                            .stroke(egui::Stroke::NONE),
                    )
                    .clicked()
                {
                    redo_detect = true;
                }
            });
        });

        ui.add_space(6.0);

        let width = ui.available_width();
        ui.add_sized(
            [width, 24.0],
            egui::TextEdit::singleline(&mut self.project)
                .hint_text("项目路径（留空则自动向上查找）")
                .text_color(BONE)
                .font(egui::FontId::new(12.5, egui::FontFamily::Proportional)),
        );

        let path = self.project.trim();
        let rust_exe = PathBuf::from(path)
            .join("app-rust")
            .join("target")
            .join("release")
            .join("doom-meter.exe");
        let node_server = PathBuf::from(path)
            .join("dist")
            .join("mcp")
            .join("server.js");
        let hint = if path.is_empty() {
            (
                "自动查找：需要 package.json，以及 Rust 构建或 dist\\mcp\\server.js".to_string(),
                MUTED,
            )
        } else if rust_exe.is_file() {
            ("已找到 Rust 原生挂件与 MCP 边车".to_string(), OK)
        } else if node_server.is_file() {
            (
                "已找到 dist/mcp/server.js（将使用 Node 边车）".to_string(),
                OK,
            )
        } else {
            (
                "未找到挂件：请先构建 app-rust（cargo build --release），或执行 npm run build"
                    .to_string(),
                WARN,
            )
        };
        ui.add_space(3.0);
        ui.label(RichText::new(hint.0).size(10.0).color(hint.1));

        if redo_detect {
            match setup::detect_project_root() {
                Ok(path) => {
                    self.project = path.display().to_string();
                    self.logs
                        .push((Level::Info, format!("已定位项目：{}", path.display())));
                }
                Err(message) => self.logs.push((Level::Warn, message)),
            }
        }
    }

    fn actions(&mut self, ui: &mut egui::Ui) {
        let mut triggered: Option<Action> = None;
        let has_target = self.selected.iter().any(|value| *value);
        ui.horizontal(|ui| {
            if ui.add_enabled(has_target, primary_button("安装")).clicked() {
                triggered = Some(Action::Install);
            }
            if ui.add(secondary_button("启动")).clicked() {
                triggered = Some(Action::Launch);
            }
            if ui.add(secondary_button("卸载")).clicked() {
                triggered = Some(Action::Uninstall);
            }
            if ui.add(secondary_button("检查状态")).clicked() {
                triggered = Some(Action::Status);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(link_button("清空日志")).clicked() {
                    self.logs.clear();
                }
            });
        });
        if let Some(action) = triggered {
            if matches!(action, Action::Uninstall) {
                self.confirm_uninstall = true;
            } else {
                self.act(action);
            }
        }
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("confirm-uninstall")).show(ctx, |ui| {
            ui.set_width(346.0);
            ui.label(RichText::new("卸载全部？").size(15.0).strong().color(BONE));
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "将移除三个客户端（Trae CN / Trae 国际版 / DeepSeek Harness）的 MCP / Hook 配置，结束正在运行的挂件，并删除本地数据目录（配置、怒气历史、日志）。删除后不可恢复。",
                )
                .size(11.5)
                .color(DIM),
            );
            ui.add_space(12.0);
            let mut confirmed = false;
            let mut cancelled = false;
            ui.horizontal(|ui| {
                if ui.add(primary_button("确认卸载")).clicked() {
                    confirmed = true;
                }
                if ui.add(secondary_button("取消")).clicked() {
                    cancelled = true;
                }
            });
            (confirmed, cancelled)
        });

        let (confirmed, cancelled) = response.inner;
        if confirmed {
            self.confirm_uninstall = false;
            self.act(Action::Uninstall);
        } else if cancelled || response.should_close() {
            self.confirm_uninstall = false;
        }
    }

    fn log_panel(&mut self, ui: &mut egui::Ui) {
        section_label(ui, "日志", "");
        let width = ui.available_width();
        let height = ui.available_height().max(90.0);
        egui::Frame::new()
            .fill(Color32::from_rgb(0x0b, 0x0a, 0x09))
            .stroke(egui::Stroke::new(1.0, LINE))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_size(egui::vec2(width - 18.0, height - 18.0));
                egui::ScrollArea::both()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        for (level, text) in &self.logs {
                            let color = match level {
                                Level::Info => DIM,
                                Level::Ok => OK,
                                Level::Warn => WARN,
                                Level::Error => ACCENT,
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text).size(11.0).color(color).monospace(),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend),
                            );
                        }
                    });
            });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 系统浅色主题会在启动后被 eframe 套用一次，这里兜底拉回深色。
        if ctx.style().visuals.panel_fill != BG {
            install_style(ctx);
        }

        // 每 0.9 秒读一次心跳，保持「挂件运行中 / 怒气」徽标准确。
        if self.last_poll.elapsed() >= Duration::from_millis(900) {
            self.widget = setup::widget_status();
            self.last_poll = Instant::now();
        }
        ctx.request_repaint_after(Duration::from_millis(900));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(16, 12)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.header(ui);
                        ui.add_space(10.0);
                        self.clients(ui);
                        ui.add_space(8.0);
                        self.scope_section(ui);
                        ui.add_space(10.0);
                        self.actions(ui);
                        ui.add_space(8.0);
                        self.log_panel(ui);
                    });
            });

        if self.confirm_uninstall {
            self.confirm_dialog(ctx);
        }
    }
}

fn section_label(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(11.5).strong().color(ACCENT));
        if !hint.is_empty() {
            ui.label(RichText::new(hint).size(10.5).color(MUTED));
        }
    });
    ui.add_space(3.0);
}

fn choice_card(
    ui: &mut egui::Ui,
    width: f32,
    selected: bool,
    content: impl FnOnce(&mut egui::Ui),
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, CARD_HEIGHT), egui::Sense::click());
    let hovered = response.hovered();
    let fill = if selected {
        CARD_SELECTED
    } else if hovered {
        CARD_HOVER
    } else {
        CARD
    };
    let stroke = if selected {
        ACCENT
    } else if hovered {
        LINE_HOVER
    } else {
        LINE
    };
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(4), fill);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(4),
        egui::Stroke::new(1.0, stroke),
        egui::StrokeKind::Inside,
    );
    if selected {
        // 选中卡片顶部压一条血色强调线
        painter.line_segment(
            [
                egui::pos2(rect.left() + 1.0, rect.top() + 1.0),
                egui::pos2(rect.right() - 1.0, rect.top() + 1.0),
            ],
            egui::Stroke::new(1.0, ACCENT),
        );
    }

    let inner = rect.shrink2(egui::vec2(12.0, 8.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    content(&mut child);

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

fn check_box(ui: &mut egui::Ui, checked: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        egui::CornerRadius::same(3),
        if checked {
            ACCENT
        } else {
            Color32::TRANSPARENT
        },
    );
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(3),
        egui::Stroke::new(1.2, if checked { ACCENT } else { MUTED }),
        egui::StrokeKind::Inside,
    );
    if checked {
        let stroke = egui::Stroke::new(1.6, BONE);
        painter.line_segment(
            [
                egui::pos2(rect.left() + 3.2, rect.center().y),
                egui::pos2(rect.center().x - 0.4, rect.bottom() - 3.4),
            ],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(rect.center().x - 0.4, rect.bottom() - 3.4),
                egui::pos2(rect.right() - 2.8, rect.top() + 3.2),
            ],
            stroke,
        );
    }
}

fn chip(ui: &mut egui::Ui, text: &str, color: Color32) {
    let background = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 26);
    ui.label(
        RichText::new(text)
            .size(10.5)
            .color(color)
            .background_color(background),
    );
}

fn agent_summary(agent: Agent, state: AgentState) -> String {
    let mcp = if state.mcp {
        "MCP 已装"
    } else {
        "MCP 未装"
    };
    if agent == Agent::Dsh {
        return if state.hook {
            format!("{mcp} · 注入已装")
        } else {
            mcp.to_string()
        };
    }
    let hook = match (state.hook, state.script) {
        (true, true) => "Hook 已装",
        (false, false) => "Hook 未装",
        _ => "Hook 不完整",
    };
    format!("{mcp} · {hook}")
}

fn agent_color(state: AgentState) -> Color32 {
    if state.mcp && state.hook && state.script {
        OK
    } else if state.configured() {
        WARN
    } else {
        MUTED
    }
}

fn pill(ui: &mut egui::Ui, selected: bool, text: &str) -> egui::Response {
    let text = RichText::new(text)
        .size(12.0)
        .color(if selected { BONE } else { DIM });
    let button = egui::Button::new(text)
        .fill(if selected { BLOOD } else { CARD })
        .stroke(egui::Stroke::new(1.0, if selected { BLOOD } else { LINE }))
        .corner_radius(egui::CornerRadius::same(3))
        .min_size(egui::vec2(0.0, 24.0));
    ui.add(button)
}

fn primary_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(13.5).strong().color(BONE))
        .fill(BLOOD)
        .stroke(egui::Stroke::new(1.0, ACCENT))
        .corner_radius(egui::CornerRadius::same(3))
        .min_size(egui::vec2(108.0, 32.0))
}

fn secondary_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(12.5).color(DIM))
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0, LINE))
        .corner_radius(egui::CornerRadius::same(3))
        .min_size(egui::vec2(84.0, 32.0))
}

fn link_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(11.5).color(MUTED))
        .fill(Color32::TRANSPARENT)
        .stroke(egui::Stroke::NONE)
}

fn install_fonts(ctx: &egui::Context) {
    // egui 内置字体不含中文；按顺序找系统的中文 TTF（TTC 字体集不在此列，避免解析失败）。
    const CANDIDATES: [&str; 4] = [
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\simfang.ttf",
        r"C:\Windows\Fonts\simkai.ttf",
    ];

    for path in CANDIDATES {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "cjk".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("cjk".to_owned());
        }
        ctx.set_fonts(fonts);
        return;
    }
}

fn install_style(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = BG;
    visuals.extreme_bg_color = Color32::from_rgb(0x0b, 0x0a, 0x09);
    visuals.faint_bg_color = CARD;
    visuals.override_text_color = Some(BONE);
    visuals.selection.bg_fill = BLOOD;
    visuals.selection.stroke = egui::Stroke::new(1.0, BONE);
    visuals.hyperlink_color = ACCENT;
    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, LINE);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, DIM);
    visuals.widgets.inactive.bg_fill = CARD;
    visuals.widgets.inactive.weak_bg_fill = CARD;
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, DIM);
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, LINE);
    visuals.widgets.hovered.bg_fill = CARD_HOVER;
    visuals.widgets.hovered.weak_bg_fill = CARD_HOVER;
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, BONE);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, LINE_HOVER);
    visuals.widgets.active.bg_fill = CARD_HOVER;
    visuals.widgets.active.weak_bg_fill = CARD_HOVER;
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, BONE);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 5.0);
    style.spacing.button_padding = egui::vec2(12.0, 5.0);
    style.text_styles = [
        (
            egui::TextStyle::Heading,
            egui::FontId::new(19.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Body,
            egui::FontId::new(13.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Button,
            egui::FontId::new(13.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Small,
            egui::FontId::new(10.5, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Monospace,
            egui::FontId::new(11.5, egui::FontFamily::Monospace),
        ),
    ]
    .into();
    ctx.set_style(style);
}
