use super::*;

pub(super) fn about_sections() -> Vec<Section> {
    vec![
        Section {
            id: "about",
            settings: vec![
                Setting::new("about.website", Control::Action { danger: false })
                    .keywords(&["website", "homepage", "download"]),
                Setting::new("about.github", Control::Action { danger: false }).keywords(&[
                    "github",
                    "source",
                    "repository",
                    "open source",
                ]),
                Setting::new(
                    "control.reopenOnboarding",
                    Control::Action { danger: false },
                )
                .keywords(&["onboarding", "guide", "welcome", "help"]),
            ],
        },
        Section {
            id: "updates",
            settings: vec![
                Setting::new("about.checkUpdates", Control::Action { danger: false })
                    .keywords(&["update", "version"]),
            ],
        },
        Section {
            id: "diagnostics",
            settings: vec![
                Setting::new(
                    "diagnostics.reportProblem",
                    Control::Action { danger: false },
                )
                .keywords(&[
                    "feedback", "bug", "report", "problem", "issue", "log", "反馈", "日志",
                ]),
                Setting::new("localData.logDirectory", Control::Action { danger: false })
                    .keywords(&["log", "diagnostic"]),
                Setting::new(
                    "diagnostics.resetPreferences",
                    Control::Action { danger: true },
                )
                .keywords(&["reset", "preferences"]),
            ],
        },
    ]
}
