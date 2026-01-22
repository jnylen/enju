// Copyright (C) 2025  davic
//
// This file is part of enju.
//
// Enju is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// Enju is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with Enju.  If not, see <http://www.gnu.org/licenses/>.

use crate::config::ServerCfg;
use crate::errors::*;
use meval;
use reqwest::blocking::Client;
use serde::Deserialize;

#[derive(Deserialize, Debug)]
struct ExchangeRateResponse {
    result: String,
    conversion_result: f64,
}

fn convert_units(amount: f64, from: &str, to: &str) -> Option<f64> {
    let from = from.to_lowercase();
    let to = to.to_lowercase();

    // Temperature
    let temp_units = ["c", "celsius", "f", "fahrenheit", "k", "kelvin"];
    if temp_units.contains(&from.as_str()) && temp_units.contains(&to.as_str()) {
        let from_unit = match from.as_str() {
            "c" | "celsius" => "c",
            "f" | "fahrenheit" => "f",
            "k" | "kelvin" => "k",
            _ => return None,
        };
        let to_unit = match to.as_str() {
            "c" | "celsius" => "c",
            "f" | "fahrenheit" => "f",
            "k" | "kelvin" => "k",
            _ => return None,
        };

        let celsius = match from_unit {
            "c" => amount,
            "f" => (amount - 32.0) * 5.0 / 9.0,
            "k" => amount - 273.15,
            _ => unreachable!(),
        };

        return Some(match to_unit {
            "c" => celsius,
            "f" => celsius * 9.0 / 5.0 + 32.0,
            "k" => celsius + 273.15,
            _ => unreachable!(),
        });
    }

    // Length (base: meter)
    let length_units = [
        ("mm", 0.001),
        ("cm", 0.01),
        ("m", 1.0),
        ("km", 1000.0),
        ("in", 0.0254),
        ("inch", 0.0254),
        ("inches", 0.0254),
        ("ft", 0.3048),
        ("foot", 0.3048),
        ("feet", 0.3048),
        ("yd", 0.9144),
        ("yard", 0.9144),
        ("yards", 0.9144),
        ("mi", 1609.344),
        ("mile", 1609.344),
        ("miles", 1609.344),
    ];

    // Weight (base: gram)
    let weight_units = [
        ("mg", 0.001),
        ("g", 1.0),
        ("kg", 1000.0),
        ("t", 1000000.0),
        ("ton", 1000000.0),
        ("tons", 1000000.0),
        ("oz", 28.3495),
        ("ounce", 28.3495),
        ("ounces", 28.3495),
        ("lb", 453.592),
        ("pound", 453.592),
        ("pounds", 453.592),
    ];

    // Volume (base: liter)
    let volume_units = [
        ("ml", 0.001),
        ("l", 1.0),
        ("liter", 1.0),
        ("liters", 1.0),
        ("gal", 3.78541),
        ("gallon", 3.78541),
        ("gallons", 3.78541),
        ("qt", 0.946353),
        ("quart", 0.946353),
        ("quarts", 0.946353),
        ("pt", 0.473176),
        ("pint", 0.473176),
        ("pints", 0.473176),
        ("cup", 0.236588),
        ("cups", 0.236588),
        ("fl oz", 0.0295735),
        ("fluid ounce", 0.0295735),
        ("fluid ounces", 0.0295735),
    ];

    if let (Some(f_factor), Some(t_factor)) = (
        length_units
            .iter()
            .find(|(u, _)| *u == from)
            .map(|(_, f)| f),
        length_units.iter().find(|(u, _)| *u == to).map(|(_, f)| f),
    ) {
        return Some(amount * f_factor / t_factor);
    }

    if let (Some(f_factor), Some(t_factor)) = (
        weight_units
            .iter()
            .find(|(u, _)| *u == from)
            .map(|(_, f)| f),
        weight_units.iter().find(|(u, _)| *u == to).map(|(_, f)| f),
    ) {
        return Some(amount * f_factor / t_factor);
    }

    if let (Some(f_factor), Some(t_factor)) = (
        volume_units
            .iter()
            .find(|(u, _)| *u == from)
            .map(|(_, f)| f),
        volume_units.iter().find(|(u, _)| *u == to).map(|(_, f)| f),
    ) {
        return Some(amount * f_factor / t_factor);
    }

    None
}

pub fn handle(_cfg: &ServerCfg, msg: &str, nick: &str) -> Result<String> {
    let parts: Vec<&str> = msg.split_whitespace().collect();
    if parts.len() != 4 || (parts[2] != "in" && parts[2] != "to" && parts[2] != "as") {
        // Try to evaluate as math expression
        if let Ok(res) = meval::eval_str(msg) {
            return Ok(format!("{}: {} = {}", nick, msg, res));
        }
        return Ok(format!("{}: Usage: .c <amount> <unit/currency> in/to/as <unit/currency> (or a math expression)", nick));
    }

    let amount_str = parts[0];
    let from_unit = parts[1];
    let to_unit = parts[3];

    let amount: f64 = match amount_str.parse() {
        Ok(v) => v,
        Err(_) => match meval::eval_str(amount_str) {
            Ok(v) => v,
            Err(_) => return Ok(format!("{}: Invalid amount", nick)),
        },
    };

    // Try unit conversion first
    if let Some(res) = convert_units(amount, from_unit, to_unit) {
        return Ok(format!(
            "{}: {} {} is {:.2} {}",
            nick, amount, from_unit, res, to_unit
        ));
    }

    // Fallback to currency conversion
    let from_currency = from_unit.to_uppercase();
    let to_currency = to_unit.to_uppercase();

    let api_key = "1d6357cbddcb5a8ca3e885ad";
    let url = format!(
        "https://v6.exchangerate-api.com/v6/{}/pair/{}/{}/{}",
        api_key, from_currency, to_currency, amount
    );

    let client = Client::new();
    let res = client.get(&url).send()?;

    if !res.status().is_success() {
        return Ok(format!("{}: Failed to fetch exchange rate", nick));
    }

    let body: ExchangeRateResponse = res.json()?;

    if body.result != "success" {
        return Ok(format!("{}: API returned error", nick));
    }

    Ok(format!(
        "{}: {} {} is {:.2} {}",
        nick, amount, from_currency, body.conversion_result, to_currency
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ServerCfg;

    #[test]
    fn test_math_eval() {
        let cfg = ServerCfg {
            address: "".to_string(),
            port: 0,
            nickname: "".to_string(),
            alt_nicknames: None,
            nick_password: "".to_string(),
            server_password: None,
            database: "".to_string(),
            weather_secret: None,
            wolframalpha_appid: None,
            youtube_key: None,
            omdb_key: None,
            serpapi_key: None,
            google_search_id: None,
            google_search_key: None,
            ids_moe_api_key: None,
            openrouter_api_key: None,
            openrouter_model: None,
            max_burst_messages: None,
            burst_window_length: None,
            owners: vec![],
            wormy_nick: None,
            channels: vec![],
            use_ssl: false,
            verify_cert: false,
            web_server: None,
        };

        let res = handle(&cfg, "9+1/12*pi", "user").unwrap();
        assert!(res.contains("user: 9+1/12*pi = 9.261799"));

        let res = handle(&cfg, "2 + 2", "user").unwrap();
        assert_eq!(res, "user: 2 + 2 = 4");

        // Test unit conversions
        let res = handle(&cfg, "100 C in F", "user").unwrap();
        assert_eq!(res, "user: 100 C is 212.00 F");

        let res = handle(&cfg, "0 Celsius to Kelvin", "user").unwrap();
        assert_eq!(res, "user: 0 Celsius is 273.15 Kelvin");

        let res = handle(&cfg, "1 m in cm", "user").unwrap();
        assert_eq!(res, "user: 1 m is 100.00 cm");

        let res = handle(&cfg, "1000 g as kg", "user").unwrap();
        assert_eq!(res, "user: 1000 g is 1.00 kg");

        let res = handle(&cfg, "1 mile to km", "user").unwrap();
        assert_eq!(res, "user: 1 mile is 1.61 km");

        let res = handle(&cfg, "1 gallon to liters", "user").unwrap();
        assert_eq!(res, "user: 1 gallon is 3.79 liters");

        // Test math in currency amount (this will fail in test because of API call, but we can check if it reaches that point)
        // Actually, let's just test the math part.
    }
}
