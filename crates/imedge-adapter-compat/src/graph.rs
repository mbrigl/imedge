//! The answer of `rrd.graph` as the PHP node gives it: what rrdtool's `graphv` prints before
//! the image (`graph_*`, `image_*`, `value_*`, `print[n]`, `legend[n]`), the image as a data URI,
//! and the sizes.
//!
//! LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — the fields of the graph info
//! `rrd.graph` answers and the form of its inline image.

use serde_json::{Map, Value, json};

use crate::Failure;

/// The answer to `rrd.graph` for the output of a `graphv` command.
pub fn info(output: &[u8], format: &str, seconds: f64) -> Result<Value, Failure> {
    let mut graph = Map::new();
    let mut image = Map::new();
    let mut value = Map::new();
    let mut print = Vec::new();
    let mut legend = Vec::new();
    let mut position = 0;
    let blob = loop {
        let end = output[position..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|i| position + i)
            .ok_or_else(|| {
                Failure::method(format!(
                    "Unable to parse rrdgraph info, there is no more newline after char #{position}"
                ))
            })?;
        let line = String::from_utf8_lossy(&output[position..end]).into_owned();
        position = end + 1;
        let Some((key, text)) = line.split_once(" = ") else {
            return Err(Failure::method(format!(
                "Unable to parse rrdgraph info line: '{line}'"
            )));
        };
        if key == "image" {
            break text
                .strip_prefix("BLOB_SIZE:")
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
        }
        if let Some(index) = indexed(key, "print") {
            print.push((index, printed(text)));
        } else if let Some(index) = indexed(key, "legend") {
            legend.push((index, Value::from(text)));
        } else if indexed(key, "coords").is_some() {
        } else if let Some((space, name)) = key.split_once('_') {
            match space {
                "graph" => {
                    graph.insert(
                        name.into(),
                        Value::from(text.trim().parse::<i64>().unwrap_or(0)),
                    );
                }
                "image" => {
                    image.insert(
                        name.into(),
                        Value::from(text.trim().parse::<i64>().unwrap_or(0)),
                    );
                }
                "value" => {
                    value.insert(name.into(), json!(localized_float(text)));
                }
                _ => {}
            }
        }
    };
    print.sort_by_key(|(i, _)| *i);
    legend.sort_by_key(|(i, _)| *i);
    let kind = content_type(format)?;
    Ok(json!({
        "legend": legend.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "print": print.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "headerLength": position,
        "imageSize": blob,
        "graph": none_if_empty(graph),
        "image": none_if_empty(image),
        "value": none_if_empty(value),
        "timeSpent": seconds,
        "format": format.to_lowercase(),
        "type": kind,
        "raw": inline(&output[position..], kind),
    }))
}

fn none_if_empty(map: Map<String, Value>) -> Value {
    if map.is_empty() {
        Value::Null
    } else {
        Value::Object(map)
    }
}

fn indexed(key: &str, name: &str) -> Option<u64> {
    key.strip_prefix(name)?
        .strip_prefix('[')?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// A printed value: a quoted integer or decimal number becomes a number, anything else stays
/// text.
fn printed(text: &str) -> Value {
    if let Some(inner) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        let number = inner.strip_prefix('-').unwrap_or(inner);
        let (whole, fraction) = match number.find([',', '.']) {
            Some(i) => (&number[..i], Some(&number[i + 1..])),
            None => (number, None),
        };
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if digits(whole) && fraction.is_none_or(digits) {
            return match fraction {
                Some(_) => json!(localized_float(inner)),
                None => json!(inner.parse::<i64>().unwrap_or(0)),
            };
        }
    }
    Value::from(text)
}

/// A float that may be written with a decimal comma.
fn localized_float(text: &str) -> f64 {
    text.trim().replace(',', ".").parse().unwrap_or(f64::NAN)
}

fn content_type(format: &str) -> Result<&'static str, Failure> {
    Ok(match format.to_uppercase().as_str() {
        "SVG" => "image/svg+xml",
        "PNG" => "image/png",
        "JSON" | "JSONTIME" => "application/json",
        "CSV" | "SSV" | "TSV" => "text/csv",
        "XML" | "XMLENUM" => "application/xml",
        "PDF" => "application/pdf",
        "EPS" => "application/postscript",
        _ => {
            return Err(Failure::method(format!(
                "Image format {format} is not supported"
            )));
        }
    })
}

/// The image as a data URI: an SVG as text with few characters escaped, any other as base64.
fn inline(image: &[u8], kind: &str) -> String {
    if kind == "image/svg+xml" {
        let mut text = String::with_capacity(image.len());
        for c in String::from_utf8_lossy(image).chars() {
            match c {
                '\r' | '\n' => {}
                '\'' => text.push_str("%27"),
                '"' => text.push('\''),
                '<' => text.push_str("%3C"),
                '>' => text.push_str("%3E"),
                '#' => text.push_str("%23"),
                c => text.push(c),
            }
        }
        return format!("data:{kind};utf8,{text}");
    }
    format!("data:{kind};base64,{}", base64(image))
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphv_output_becomes_the_graph_info_of_the_php_node() {
        let output = b"graph_left = 51\ngraph_top = 15\ngraph_width = 200\ngraph_height = 80\n\
image_width = 281\nimage_height = 121\ngraph_start = 1795000000\ngraph_end = 1795000060\n\
value_min = 0.0000000000e+00\nvalue_max = 6,0000000000e+00\nprint[0] = \"52.5\"\n\
print[1] = \"7\"\nprint[2] = \"n/a\"\nlegend[0] = in\nimage = BLOB_SIZE:12\n<svg a=\"#\"/>";
        let info = info(output, "SVG", 0.25).unwrap();
        assert_eq!(
            info["graph"],
            json!({"left": 51, "top": 15, "width": 200, "height": 80, "start": 1795000000, "end": 1795000060})
        );
        assert_eq!(info["image"], json!({"width": 281, "height": 121}));
        assert_eq!(info["value"], json!({"min": 0.0, "max": 6.0}));
        assert_eq!(info["print"], json!([52.5, 7, "\"n/a\""]));
        assert_eq!(info["legend"], json!(["in"]));
        assert_eq!(info["imageSize"], 12);
        assert_eq!(info["format"], "svg");
        assert_eq!(info["type"], "image/svg+xml");
        assert_eq!(info["raw"], "data:image/svg+xml;utf8,%3Csvg a='%23'/%3E");
        assert_eq!(info["headerLength"], output.len() - b"<svg a=\"#\"/>".len());
    }

    #[test]
    fn output_without_graph_info_is_refused() {
        assert!(info(b"no info", "SVG", 0.0).is_err());
        assert!(info(b"image = BLOB_SIZE:0\n", "GIF", 0.0).is_err());
    }

    #[test]
    fn base64_pads() {
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
    }
}
