//! The weather from Open-Meteo: free, no key. Geocoding, then the forecast.
//!
//! The requests go through `/usr/bin/curl`, which every Mac has. It uses the
//! system trust store and needs no TLS crate. A stop kills it within 50 ms.

use std::io::Read as _;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;
use voice_commands_contract::{Cancel, CommandError, Forecast, Language, Weather};

const CURL: &str = "/usr/bin/curl";
const GEOCODING: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";
/// The most seconds that one request takes.
const TIMEOUT_SECONDS: &str = "10";
/// How often the wait looks at the cancel token.
const STEP: Duration = Duration::from_millis(50);

/// The weather service.
#[derive(Debug, Default)]
pub struct OpenMeteo;

fn failed(reason: impl std::fmt::Display) -> CommandError {
    CommandError::Failed(reason.to_string())
}

/// One GET request. `curl` encodes the query, so a spoken name cannot change the address.
fn get(url: &str, query: &[(&str, &str)], cancel: &Cancel) -> Result<Value, CommandError> {
    if cancel.is_cancelled() {
        return Err(CommandError::Cancelled);
    }
    let mut command = Command::new(CURL);
    command
        .args([
            "--silent",
            "--show-error",
            "--fail",
            "--max-time",
            TIMEOUT_SECONDS,
            "--get",
            url,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null());
    for (key, value) in query {
        command
            .arg("--data-urlencode")
            .arg(format!("{key}={value}"));
    }
    let mut child = command.spawn().map_err(failed)?;
    let status = loop {
        if cancel.is_cancelled() {
            // The process may have ended by itself in the meantime.
            let _ignored = child.kill();
            let _waited = child.wait();
            return Err(CommandError::Cancelled);
        }
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        std::thread::sleep(STEP);
    };
    let mut text = String::new();
    if let Some(mut out) = child.stdout.take() {
        out.read_to_string(&mut text).map_err(failed)?;
    }
    if !status.success() {
        return Err(failed(format!("curl exited with {status}")));
    }
    serde_json::from_str(&text).map_err(failed)
}

fn number(value: &Value, path: &[&str]) -> Option<f64> {
    path.iter()
        .try_fold(value, |v, key| v.get(key))
        .and_then(Value::as_f64)
}

fn first(value: &Value, path: &[&str]) -> Option<f64> {
    let list = path.iter().try_fold(value, |v, key| v.get(key))?;
    list.get(0).and_then(Value::as_f64)
}

fn place(
    places: &[String],
    language: Language,
    cancel: &Cancel,
) -> Result<(String, f64, f64), CommandError> {
    for name in places {
        let found = get(
            GEOCODING,
            &[
                ("name", name),
                ("count", "1"),
                ("language", language.code()),
                ("format", "json"),
            ],
            cancel,
        )?;
        let Some(top) = found.get("results").and_then(|r| r.get(0)) else {
            continue;
        };
        if let (Some(lat), Some(lon), Some(label)) = (
            number(top, &["latitude"]),
            number(top, &["longitude"]),
            top.get("name").and_then(Value::as_str),
        ) {
            return Ok((label.to_owned(), lat, lon));
        }
    }
    Err(CommandError::UnknownPlace)
}

fn fetch(places: &[String], language: Language, cancel: &Cancel) -> Result<Forecast, CommandError> {
    let (label, lat, lon) = place(places, language, cancel)?;
    let data = get(
        FORECAST,
        &[
            ("latitude", &lat.to_string()),
            ("longitude", &lon.to_string()),
            ("current", "temperature_2m,weather_code"),
            ("daily", "temperature_2m_max,temperature_2m_min"),
            ("forecast_days", "1"),
            ("timezone", "auto"),
        ],
        cancel,
    )?;
    let missing = || CommandError::Failed("the forecast has no data".to_owned());
    let code = number(&data, &["current", "weather_code"]).ok_or_else(missing)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a WMO code is a small whole number"
    )]
    #[expect(clippy::as_conversions, reason = "f64 has no TryFrom to u8")]
    let code = code as u8;
    Ok(Forecast {
        place: label,
        temperature: number(&data, &["current", "temperature_2m"]).ok_or_else(missing)?,
        high: first(&data, &["daily", "temperature_2m_max"]).ok_or_else(missing)?,
        low: first(&data, &["daily", "temperature_2m_min"]).ok_or_else(missing)?,
        code,
    })
}

impl Weather for OpenMeteo {
    fn forecast(
        &self,
        places: &[String],
        language: Language,
        cancel: &Cancel,
    ) -> Result<Forecast, CommandError> {
        fetch(places, language, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_wait_ends_at_once() {
        let cancel = Cancel::new();
        cancel.cancel();
        let started = std::time::Instant::now();
        let result = OpenMeteo.forecast(&["Kazan".to_owned()], Language::En, &cancel);
        assert_eq!(result, Err(CommandError::Cancelled));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "no request starts"
        );
    }

    #[test]
    fn numbers_come_from_nested_json() {
        let data: Value = serde_json::from_str(
            r#"{"current":{"temperature_2m":4.5},"daily":{"temperature_2m_max":[7.0]}}"#,
        )
        .unwrap();
        assert_eq!(number(&data, &["current", "temperature_2m"]), Some(4.5));
        assert_eq!(first(&data, &["daily", "temperature_2m_max"]), Some(7.0));
        assert_eq!(number(&data, &["current", "nope"]), None);
    }
}
