//! Prompt for bounded parameter values for one native statement execution.

use std::collections::BTreeMap;
use std::fmt;

use codeyard_extension::prelude::{Context, Error, InputOptions, PickOptions, Result};
use serde::Serialize;

pub(crate) const MAX_PARAMETERS: usize = 24;
pub(crate) const MAX_PARAMETER_NAME_BYTES: usize = 64;
pub(crate) const MAX_PARAMETER_VALUE_BYTES: usize = 4096;
pub(crate) const MAX_PARAMETER_TOTAL_BYTES: usize = 48 * 1024;

pub(crate) type Bindings = BTreeMap<String, Parameter>;

#[derive(Clone, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "text", rename_all = "snake_case")]
pub(crate) enum Parameter {
    Text(String),
    Integer(String),
    Real(String),
    Boolean(String),
    Null,
}

impl fmt::Debug for Parameter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Text(_) => "Text(<redacted>)",
            Self::Integer(_) => "Integer(<redacted>)",
            Self::Real(_) => "Real(<redacted>)",
            Self::Boolean(_) => "Boolean(<redacted>)",
            Self::Null => "Null",
        })
    }
}

impl Parameter {
    fn value_bytes(&self) -> usize {
        match self {
            Self::Text(text) | Self::Integer(text) | Self::Real(text) | Self::Boolean(text) => text.len(),
            Self::Null => 0,
        }
    }
}

/// Prompt once per name in its first occurrence order. Any dismissal cancels the whole request.
pub(crate) async fn prompt(ctx: &Context, names: &[String]) -> Result<Option<Bindings>> {
    let names = unique_names(names)?;
    let mut bindings = BTreeMap::new();
    let mut bytes = 0;
    for name in names {
        let Some(parameter) = choose_value(ctx, name).await? else { return Ok(None) };
        bytes += parameter.value_bytes();
        if bytes > MAX_PARAMETER_TOTAL_BYTES {
            return Err(Error::Invalid("The combined parameter values must fit within 48 KiB.".into()));
        }
        bindings.insert(name.to_owned(), parameter);
    }
    Ok(Some(bindings))
}

fn unique_names(names: &[String]) -> Result<Vec<&str>> {
    let mut unique = Vec::new();
    for name in names {
        let valid = name.len() <= MAX_PARAMETER_NAME_BYTES
            && name.as_bytes().split_first().is_some_and(|(&first, rest)| {
                (first.is_ascii_alphabetic() || first == b'_') && rest.iter().all(|&byte| byte.is_ascii_alphanumeric() || byte == b'_')
            });
        if !valid {
            return Err(Error::Invalid(
                "Expected an SQL parameter name of up to 64 ASCII letters, digits, or underscores, starting with a letter or underscore.".into(),
            ));
        }
        if unique.contains(&name.as_str()) {
            continue;
        }
        if unique.len() == MAX_PARAMETERS {
            return Err(Error::Invalid(format!("Use up to {MAX_PARAMETERS} named parameters in one statement.")));
        }
        unique.push(name.as_str());
    }
    Ok(unique)
}

async fn choose_value(ctx: &Context, name: &str) -> Result<Option<Parameter>> {
    let options = PickOptions { title: Some(format!("Type for {name}")), ..Default::default() };
    let choice = ctx.quick_pick(["Text", "Masked text", "Integer", "Real number", "Boolean", "SQL NULL"], options).await?;
    match choice {
        Some(index @ 0..=3) => {
            let options = InputOptions { prompt: Some(format!("Value for {name}")), password: index == 1, ..Default::default() };
            let Some(text) = ctx.input(options).await? else { return Ok(None) };
            input_value(index, text).map(Some)
        }
        Some(4) => {
            let options = PickOptions { title: Some(format!("Value for {name}")), ..Default::default() };
            let boolean = match ctx.quick_pick(["True", "False"], options).await? {
                Some(0) => "true",
                Some(1) => "false",
                _ => return Ok(None),
            };
            Ok(Some(Parameter::Boolean(boolean.into())))
        }
        Some(5) => Ok(Some(Parameter::Null)),
        _ => Ok(None),
    }
}

fn input_value(index: usize, text: String) -> Result<Parameter> {
    if text.len() > MAX_PARAMETER_VALUE_BYTES || text.contains('\0') {
        return Err(Error::Invalid(format!("Parameter values must be at most {MAX_PARAMETER_VALUE_BYTES} UTF-8 bytes without NUL characters.")));
    }
    let trimmed = text.trim();
    match index {
        0 | 1 => Ok(Parameter::Text(text)),
        2 if trimmed.parse::<i64>().is_ok() => Ok(Parameter::Integer(trimmed.into())),
        2 => Err(Error::Invalid("Enter a signed 64-bit decimal integer.".into())),
        _ if trimmed.parse::<f64>().is_ok_and(f64::is_finite) => Ok(Parameter::Real(trimmed.into())),
        _ => Err(Error::Invalid("Enter a finite decimal number.".into())),
    }
}

#[cfg(test)]
mod tests {
    use codeyard_extension::prelude::{Extension, Value, json};
    use codeyard_extension_test::{Call, MockHost};

    use super::*;

    struct ParameterFixture;

    impl Extension for ParameterFixture {
        fn activate(ctx: Context) -> Result<()> {
            ctx.command("parameters", async |ctx, names| {
                let names: Vec<String> = serde_json::from_value(names)?;
                prompt(&ctx, &names).await
            });
            Ok(())
        }
    }

    #[test]
    fn prompts_once_per_parameter_and_preserves_wire_kind() {
        let host = MockHost::new();
        host.activate::<ParameterFixture>().unwrap();
        host.answer_pick(&[0]).answer_input("  exact text 🙂  ");
        host.answer_pick(&[1]).answer_input("fixture secret");
        host.answer_pick(&[2]).answer_input(" -42 ");
        host.answer_pick(&[3]).answer_input(" 1.5e-7 ");
        host.answer_pick(&[4]).answer_pick(&[1]);
        host.answer_pick(&[5]);
        let result = host.command("parameters", json!(["value", "secret", "id", "ratio", "flag", "missing", "value"])).unwrap();
        assert_eq!(
            result,
            json!({
                "value": {"kind":"text", "text":"  exact text 🙂  "},
                "secret": {"kind":"text", "text":"fixture secret"},
                "id": {"kind":"integer", "text":"-42"},
                "ratio": {"kind":"real", "text":"1.5e-7"},
                "flag": {"kind":"boolean", "text":"false"},
                "missing": {"kind":"null"}
            })
        );

        let calls = host.calls();
        let titles: Vec<_> = calls
            .iter()
            .filter_map(|call| match call {
                Call::QuickPick { options, .. } => options.title.as_deref().filter(|title| title.starts_with("Type for ")),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["Type for value", "Type for secret", "Type for id", "Type for ratio", "Type for flag", "Type for missing"]);
        assert!(calls.iter().any(|call| matches!(call, Call::InputBox(options) if options.password && options.value.is_none())));
        assert!(host.storage().is_empty());
        assert!(host.secrets().is_empty());
    }

    #[test]
    fn cancellation_returns_no_partial_bindings() {
        let host = MockHost::new();
        host.activate::<ParameterFixture>().unwrap();
        host.answer_pick(&[0]).answer_input("first value").answer_pick(&[1]).dismiss_input();
        assert_eq!(host.command("parameters", json!(["first", "cancelled"])).unwrap(), Value::Null);
        assert!(host.storage().is_empty());
    }

    #[test]
    fn validates_names_typed_values_and_per_value_limits_without_echoing_input() {
        assert!(unique_names(&["_valid9".into(), "A".repeat(MAX_PARAMETER_NAME_BYTES)]).is_ok());
        for name in ["".into(), "9first".into(), "naïve".into(), "x".repeat(MAX_PARAMETER_NAME_BYTES + 1)] {
            assert!(unique_names(&[name]).is_err());
        }
        let names: Vec<_> = (0..=MAX_PARAMETERS).map(|index| format!("value{index}")).collect();
        assert!(unique_names(&names).is_err());
        assert!(input_value(2, i64::MIN.to_string()).is_ok());
        assert!(input_value(2, "9223372036854775808".into()).is_err());
        assert!(input_value(3, "1e999".into()).is_err());
        assert!(input_value(3, "NaN".into()).is_err());
        assert!(input_value(0, "🙂".repeat(MAX_PARAMETER_VALUE_BYTES / 4 + 1)).is_err());
        assert!(input_value(0, "value\0".into()).is_err());
        let input = "fixture secret";
        assert!(!input_value(2, input.into()).unwrap_err().to_string().contains(input));
        assert!(!format!("{:?}", Parameter::Text(input.into())).contains(input));
    }

    #[test]
    fn rejects_combined_value_budget() {
        let host = MockHost::new();
        host.activate::<ParameterFixture>().unwrap();
        let names: Vec<_> = (0..=MAX_PARAMETER_TOTAL_BYTES / MAX_PARAMETER_VALUE_BYTES).map(|index| format!("value{index}")).collect();
        let value = "x".repeat(MAX_PARAMETER_VALUE_BYTES);
        for _ in &names {
            host.answer_pick(&[0]).answer_input(&value);
        }
        let error = host.command("parameters", json!(names)).unwrap_err();
        assert!(error.to_string().contains("combined parameter values"));
        assert!(host.storage().is_empty());
    }
}
