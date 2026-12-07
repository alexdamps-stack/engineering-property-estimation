use std::{borrow::Cow, sync::OnceLock};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecimalPreference {
    #[default]
    System,
    Dot,
    Comma,
}

impl DecimalPreference {
    pub const ALL: [Self; 3] = [Self::System, Self::Dot, Self::Comma];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Follow system",
            Self::Dot => "Dot (.)",
            Self::Comma => "Comma (,)",
        }
    }

    pub fn resolve(self) -> DecimalSeparator {
        match self {
            Self::System => *SYSTEM_DECIMAL.get_or_init(system_decimal),
            Self::Dot => DecimalSeparator('.'),
            Self::Comma => DecimalSeparator(','),
        }
    }
}

static SYSTEM_DECIMAL: OnceLock<DecimalSeparator> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecimalSeparator(char);

impl Default for DecimalSeparator {
    fn default() -> Self {
        Self('.')
    }
}

impl DecimalSeparator {
    pub fn format(self, text: String) -> String {
        if self.0 == '.' {
            text
        } else {
            text.replace('.', self.0.encode_utf8(&mut [0; 4]))
        }
    }

    pub fn parse(self, text: &str) -> Option<f64> {
        let text = text.trim();
        let normalized = if self.0 == '.' {
            Cow::Borrowed(text)
        } else if text.contains('.') {
            return None;
        } else {
            Cow::Owned(text.replace(self.0, "."))
        };
        let value = normalized.replace('−', "-").parse::<f64>().ok()?;
        value.is_finite().then_some(value)
    }

    pub fn csv_separator(self) -> char {
        if self.0 == ',' { ';' } else { ',' }
    }
}

fn system_decimal() -> DecimalSeparator {
    #[cfg(target_os = "windows")]
    fn read_symbol() -> Option<String> {
        use std::{os::windows::process::CommandExt, process::Command};

        // The user can customize the decimal symbol independently of the Windows locale.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = Command::new("reg.exe")
            .args([
                "query",
                r"HKCU\Control Panel\International",
                "/v",
                "sDecimal",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let output = String::from_utf8_lossy(&output.stdout);
        output.lines().find_map(|line| {
            let (name, value) = line.trim().split_once("REG_SZ")?;
            (name.trim() == "sDecimal").then(|| value.trim().to_owned())
        })
    }

    #[cfg(not(target_os = "windows"))]
    fn read_symbol() -> Option<String> {
        let output = std::process::Command::new("locale")
            .arg("decimal_point")
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    read_symbol()
        .and_then(|symbol| {
            let mut chars = symbol.chars();
            let first = chars.next()?;
            chars.next().is_none().then_some(DecimalSeparator(first))
        })
        .unwrap_or_default()
}
