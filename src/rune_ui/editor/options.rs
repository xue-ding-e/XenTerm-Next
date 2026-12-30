//! Values typed into the SSH editor remain local to the draft until Save.
use super::*;
use crate::config::SshOptions;

#[derive(Default)]
pub(super) struct Draft {
    pub connect: TextEdit,
    pub keepalive: TextEdit,
    pub term: String,
    pub direct: bool,
}

impl From<&SshOptions> for Draft {
    fn from(saved: &SshOptions) -> Self {
        let field =
            |value: Option<u32>| TextEdit::new(&value.map(|ms| ms.to_string()).unwrap_or_default());
        Self {
            connect: field(saved.connect_timeout_ms),
            keepalive: field(saved.keepalive_ms),
            term: saved.term.clone(),
            direct: saved.disable_proxy,
        }
    }
}

fn milliseconds(
    input: &str,
    range: std::ops::RangeInclusive<u32>,
    name: &str,
) -> Result<Option<u32>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    if input.bytes().all(|c| c.is_ascii_digit()) {
        if let Ok(ms) = input.parse::<u32>() {
            if range.contains(&ms) {
                return Ok(Some(ms));
            }
        }
    }
    let (min, max) = range.into_inner();
    Err(if is_en() {
        format!("{name} must be between {min} and {max} ms. Leave blank for the default.")
    } else {
        format!("{name}应为 {min} 至 {max} 毫秒的整数，留空使用默认值。")
    })
}

impl Draft {
    pub(super) fn options(&self) -> Result<SshOptions, String> {
        let settings = SshOptions {
            connect_timeout_ms: milliseconds(
                &self.connect.text,
                SshOptions::CONNECT_RANGE,
                t("连接超时", "Connection timeout"),
            )?,
            keepalive_ms: milliseconds(
                &self.keepalive.text,
                SshOptions::KEEPALIVE_RANGE,
                t("心跳间隔", "Keepalive interval"),
            )?,
            term: self.term.clone(),
            disable_proxy: self.direct,
        };
        settings
            .validate()
            .map_err(|_| t("请选择有效的终端类型。", "Choose a valid terminal type."))?;
        Ok(settings)
    }
}

pub(super) fn timeouts(state: &State, kit: &Kit) -> El {
    let d = &state.editor.ssh_settings;
    let timeout = t("超时时间（毫秒）", "Timeout (ms)");
    let keepalive = t("心跳时间（毫秒）", "Keepalive (ms)");
    col()
        .w_full()
        .child(ssh::field(
            timeout,
            false,
            "",
            form::input(
                kit,
                "ssh-connect-timeout",
                timeout,
                "15000",
                |e| &mut e.ssh_settings.connect,
                &d.connect,
                false,
            ),
        ))
        .child(ssh::field(
            keepalive,
            false,
            "",
            form::input(
                kit,
                "ssh-keepalive",
                keepalive,
                "30000",
                |e| &mut e.ssh_settings.keepalive,
                &d.keepalive,
                false,
            ),
        ))
}

pub(super) fn terminal(state: &State, kit: &Kit, menus: &mut Vec<El>) -> El {
    let current = &state.editor.ssh_settings.term;
    let mut values = vec![SelectOption::new("default", t("未设置", "Default"))];
    values.extend(
        SshOptions::TERMINALS
            .iter()
            .map(|&name| SelectOption::new(name, name)),
    );
    let label = t("终端类型", "Terminal type");
    let select = form::choice(
        state,
        kit,
        menus,
        "ssh-terminal-type",
        label,
        &values,
        Some(if current.is_empty() {
            "default"
        } else {
            current
        }),
        |e, value| {
            e.ssh_settings.term = if value == "default" {
                String::new()
            } else {
                value.to_owned()
            }
        },
    );
    ssh::field(
        label,
        false,
        t(
            "当前连接使用的 TERM 类型，默认使用 xterm-256color。",
            "The remote TERM value defaults to xterm-256color.",
        ),
        select,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_timing_draft_round_trips_and_does_not_replace_empty_defaults() {
        let mut draft = Draft::default();
        assert_eq!(draft.options().unwrap(), SshOptions::default());
        draft.connect.replace_text(" 1250 ");
        draft.keepalive.replace_text("55000");
        draft.term = "screen-256color".into();
        draft.direct = true;
        let values = draft.options().unwrap();
        assert_eq!(values.connect_timeout_ms, Some(1250));
        assert_eq!(values.keepalive_ms, Some(55000));
        assert_eq!(Draft::from(&values).options().unwrap(), values);
        for bad in ["0", "+3000", "-1", "300001", "4.5", "1e3", "9999999999999"] {
            draft.connect.replace_text(bad);
            assert!(draft.options().is_err(), "{bad}");
        }
        draft.connect.replace_text("");
        draft.keepalive.replace_text("999");
        assert!(draft.options().is_err());
        draft.keepalive.replace_text(" ");
        assert_eq!(draft.options().unwrap().keepalive_ms, None);
    }
}
