//! 外观页的分类标签颜色与底色开关。

use super::*;

impl Preferences {
    pub(super) fn commit_tag_color(
        &mut self,
        kind: TagKind,
        raw: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normalized = raw.trim().to_ascii_lowercase();
        let current = self
            .settings
            .clipboard
            .category_tags
            .color(kind)
            .map(str::to_owned);
        if normalized.is_empty() {
            if current.is_some() {
                let patch = values::patch(
                    "clipboard.categoryTags.colors",
                    json!({ kind.as_str(): serde_json::Value::Null }),
                );
                self.apply_patch(patch, cx);
            }
            return;
        }
        if !is_hex_color(&normalized) {
            if let Some(input) = self.tag_colors.get(&kind) {
                input.set_value(current.unwrap_or_default(), window, cx);
            }
            cx.notify();
            return;
        }
        if current.as_deref() == Some(normalized.as_str()) {
            return;
        }
        let patch = values::patch(
            "clipboard.categoryTags.colors",
            json!({ kind.as_str(): normalized }),
        );
        self.apply_patch(patch, cx);
    }

    pub(super) fn set_tag_plain(&mut self, kind: TagKind, plain: bool, cx: &mut Context<Self>) {
        let key = kind.as_str();
        let mut plain_tags = self.settings.clipboard.category_tags.plain.clone();
        if plain {
            if !plain_tags.iter().any(|entry| entry == key) {
                plain_tags.push(key.to_owned());
            }
        } else {
            plain_tags.retain(|entry| entry != key);
        }
        self.update("clipboard.categoryTags.plain", json!(plain_tags), cx);
    }

    pub(super) fn render_category_tags(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let tokens = theme::semantic(cx);
        let components = theme::components(cx);
        let columns = if self.compact_page(window) { 1 } else { 2 };
        let mut cells = Vec::with_capacity(TagKind::ALL.len());
        for kind in TagKind::ALL {
            let default = match kind {
                TagKind::Link => components.kind_tag.link,
                TagKind::Cloud => components.kind_tag.cloud,
                TagKind::Email => components.kind_tag.email,
                TagKind::Color => components.kind_tag.color,
                TagKind::Path => components.kind_tag.path,
                TagKind::Image => components.kind_tag.image,
                TagKind::Video => components.kind_tag.video,
                TagKind::Audio => components.kind_tag.audio,
                TagKind::Document => components.kind_tag.document,
                TagKind::Archive => components.kind_tag.archive,
                TagKind::Code => components.kind_tag.code,
                TagKind::Executable => components.kind_tag.executable,
                TagKind::Font => components.kind_tag.font,
                TagKind::Design => components.kind_tag.design,
                TagKind::Files => components.kind_tag.files,
                TagKind::Directory => components.kind_tag.directory,
            };
            let plain = self.settings.clipboard.category_tags.is_plain(kind);
            let (bg, fg) = match self
                .settings
                .clipboard
                .category_tags
                .color(kind)
                .and_then(theme::css_color)
            {
                Some(custom) => (custom.opacity(0.12), custom),
                None => (default.background, default.foreground),
            };
            let bg = if plain { theme::transparent() } else { bg };
            let label = i18n::t(&format!("clipboard:types.{}", tag_type_key(kind)));
            let emoji = crate::clipboard::view::tag_emoji(kind).unwrap_or("");
            let entity = cx.entity().downgrade();
            let row_id = format!("category-tag-{}", kind.as_str());
            let switch_id = format!("category-tag-visible-{}", kind.as_str());

            cells.push(
                div()
                    .id(row_id)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(space(2.))
                    .py(space(1.25))
                    .border_b_1()
                    .border_color(tokens.border.subtle)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(space(1.5))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .px(space(1.5))
                                    .rounded(radius::SM)
                                    .bg(bg)
                                    .text_color(fg)
                                    .kp_text(TextSize::Sm)
                                    .child(SharedString::from(emoji)),
                            )
                            .child(
                                div()
                                    .max_w_full()
                                    .truncate()
                                    .flex_none()
                                    .px(space(1.5))
                                    .rounded(radius::SM)
                                    .bg(bg)
                                    .text_color(fg)
                                    .kp_text(TextSize::Sm)
                                    .child(label.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(space(1.5))
                            .when_some(self.tag_colors.get(&kind), |right, input| {
                                right.child(
                                    Input::new(input)
                                        .small()
                                        .width(rems(5.5))
                                        .accessibility_label(label.clone()),
                                )
                            })
                            .child(
                                Switch::new(switch_id)
                                    .accessibility_label(label)
                                    .checked(!plain)
                                    .on_change(move |show_background, _, cx| {
                                        if let Some(entity) = entity.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.set_tag_plain(kind, !show_background, cx);
                                            });
                                        }
                                    }),
                            ),
                    ),
            );
        }

        if columns == 1 {
            return div()
                .flex()
                .flex_col()
                .w_full()
                .children(cells)
                .into_any_element();
        }
        let mut columns = [Vec::new(), Vec::new()];
        for (index, cell) in cells.into_iter().enumerate() {
            columns[index % 2].push(cell);
        }
        let [left, right] = columns;
        div()
            .flex()
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .pr(space(4.))
                    .children(left),
            )
            .child(div().flex_none().w(px(1.)).bg(tokens.border.subtle))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .pl(space(4.))
                    .children(right),
            )
            .into_any_element()
    }
}
