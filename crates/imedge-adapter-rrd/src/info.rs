//! What rrdcached's `INFO` tells of an RRD file: its format version, header size, step, data
//! sources, and archives, each as the file holds it. A line of the answer is
//! `<key> <type> <value>`, the type 0 for a float, 1 for an integer, and 2 for text, such as
//! `ds[ifInOctets].min 0 0.0000000000e+00` or `rra[0].cf 2 AVERAGE`.

use std::collections::BTreeMap;

use imedge_domain::metric_file::{Archive, DataSource};

/// The facts of a file that `INFO` gives.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub format_version: String,
    pub header_size: u64,
    pub step: u64,
    /// The data sources in the order of the file, each with its name as its alias.
    pub data_sources: Vec<DataSource>,
    /// The archives in the order of the file.
    pub archives: Vec<Archive>,
}

/// The facts of the answer's lines; none where one is missing or unreadable.
pub fn parse(lines: &[String]) -> Option<Info> {
    let mut plain: BTreeMap<&str, &str> = BTreeMap::new();
    let mut data_sources: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    let mut archives: BTreeMap<u64, BTreeMap<&str, &str>> = BTreeMap::new();
    for line in lines {
        let mut words = line.splitn(3, ' ');
        let (Some(key), Some(_), Some(value)) = (words.next(), words.next(), words.next()) else {
            continue;
        };
        if let Some(rest) = key.strip_prefix("ds[") {
            let Some((name, property)) = rest.split_once("].") else {
                continue;
            };
            data_sources
                .entry(name)
                .or_default()
                .insert(property, value);
        } else if let Some(rest) = key.strip_prefix("rra[") {
            // Nested properties, such as `rra[0].cdp_prep[1].value`, tell nothing of the layout.
            let Some((index, property)) = rest.split_once("].") else {
                continue;
            };
            if property.contains('[') {
                continue;
            }
            archives
                .entry(index.parse().ok()?)
                .or_default()
                .insert(property, value);
        } else {
            plain.insert(key, value);
        }
    }
    let mut indexed = data_sources
        .into_iter()
        .map(|(name, properties)| {
            let index: u64 = properties.get("index")?.parse().ok()?;
            Some((
                index,
                DataSource {
                    name: name.to_owned(),
                    alias: name.to_owned(),
                    kind: (*properties.get("type")?).to_owned(),
                    heartbeat: properties.get("minimal_heartbeat")?.parse().ok()?,
                    min: bound(properties.get("min")?)?,
                    max: bound(properties.get("max")?)?,
                },
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    indexed.sort_by_key(|(index, _)| *index);
    let archives = archives
        .into_values()
        .map(|properties| {
            Some(Archive {
                function: (*properties.get("cf")?).to_owned(),
                xff: properties.get("xff")?.parse().ok()?,
                steps: properties.get("pdp_per_row")?.parse().ok()?,
                rows: properties.get("rows")?.parse().ok()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Info {
        format_version: (*plain.get("rrd_version")?).to_owned(),
        header_size: plain.get("header_size")?.parse().ok()?,
        step: plain.get("step")?.parse().ok()?,
        data_sources: indexed.into_iter().map(|(_, ds)| ds).collect(),
        archives,
    })
}

/// A bound of a data source: `NaN` for unknown.
fn bound(value: &str) -> Option<Option<f64>> {
    if value.eq_ignore_ascii_case("nan") {
        return Some(None);
    }
    value.parse().ok().map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_of_info_gives_the_layout_in_file_order() {
        // rrdcached 1.9's answer to INFO for a file of two data sources and two archives.
        let answer = "filename 2 /var/lib/imedge/a.rrd
rrd_version 2 0003
step 1 1
last_update 1 1795290000
header_size 1 1184
ds[x].index 1 1
ds[x].type 2 GAUGE
ds[x].minimal_heartbeat 1 8640
ds[x].min 0 NaN
ds[x].max 0 NaN
ds[ifInOctets].index 1 0
ds[ifInOctets].type 2 DERIVE
ds[ifInOctets].minimal_heartbeat 1 8640
ds[ifInOctets].min 0 0.0000000000e+00
ds[ifInOctets].max 0 NaN
ds[ifInOctets].last_ds 2 U
rra[0].cf 2 AVERAGE
rra[0].rows 1 7200
rra[0].cur_row 1 1441
rra[0].pdp_per_row 1 1
rra[0].xff 0 5.0000000000e-01
rra[0].cdp_prep[0].value 0 NaN
rra[1].cf 2 MIN
rra[1].rows 1 11520
rra[1].pdp_per_row 1 15
rra[1].xff 0 5.0000000000e-01";
        let lines: Vec<String> = answer.lines().map(str::to_owned).collect();
        let info = parse(&lines).unwrap();
        assert_eq!(info.format_version, "0003");
        assert_eq!((info.header_size, info.step), (1184, 1));
        let defined: Vec<String> = info
            .data_sources
            .iter()
            .map(DataSource::definition)
            .collect();
        assert_eq!(
            defined,
            ["DS:ifInOctets:DERIVE:8640:0:U", "DS:x:GAUGE:8640:U:U"]
        );
        let defined: Vec<String> = info.archives.iter().map(Archive::definition).collect();
        assert_eq!(defined, ["RRA:AVERAGE:0.5:1:7200", "RRA:MIN:0.5:15:11520"]);
        assert_eq!(parse(&lines[..3]), None, "an answer without a header size");
    }
}
