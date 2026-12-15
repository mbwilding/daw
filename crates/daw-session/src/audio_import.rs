//! Settings that can be carried between hosts without copying machine-specific
//! device indexes. Resolving a name to a backend ID belongs to the desktop.
use daw_core::Settings;
use std::collections::HashMap;

#[derive(Debug, PartialEq)]
pub enum Audio {
    Device { host: &'static str, output: String, input: String },
    Rate(Option<u32>),
    Buffer(Option<u32>),
    Range { device: String, input: bool, first: u16, count: u16 },
    Alias { device: String, input: bool, channel: usize, name: String },
}

impl Audio {
    pub fn label(&self) -> String {
        let direction = |input| if input { "Input" } else { "Output" };
        match self {
            Self::Device { host, output, input } if output == input => format!("{host} • {output} (input and output)"),
            Self::Device { host, output, input } => format!("{host} • Output {output} • Input {input}"),
            Self::Rate(Some(v)) => format!("Sample rate • {v} Hz"),
            Self::Buffer(Some(v)) => format!("Buffer • {v} frames"),
            Self::Rate(None) => "Sample rate • Device default".into(),
            Self::Buffer(None) => "Buffer • Device default".into(),
            Self::Range { input, first, count, device } => format!("{}s {}–{} • {device}", direction(*input), first + 1, first + count),
            Self::Alias { input, channel, name, .. } => format!("{} {} • {name}", direction(*input), channel + 1),
        }
    }

    pub fn apply(&self, s: &mut Settings, resolve: impl FnOnce(&str, &str, &str) -> Option<(String, String)>) -> Result<bool, String> {
        fn set<T: PartialEq>(field: &mut T, value: T) -> bool {
            if *field == value { return false }
            *field = value;
            true
        }
        Ok(match self {
            Self::Device { host, output, input } => {
                let (out, ins) = resolve(host, output, input).ok_or_else(|| format!("Could not match {host} devices. Deselect the device or connect it and try again."))?;
                set(&mut s.audio.host, Some(host.to_string())) | set(&mut s.audio.device, Some(out)) | set(&mut s.audio.input, Some(ins))
            }
            Self::Rate(rate) => set(&mut s.audio.sample_rate, *rate),
            Self::Buffer(size) => set(&mut s.audio.buffer, *size),
            Self::Range { device, input, first, count } => {
                let ports = if *input { &mut s.input_ports } else { &mut s.output_ports };
                let port = ports.entry(device.clone()).or_default();
                set(&mut port.first, *first) | set(&mut port.count, Some(*count))
            }
            Self::Alias { device, input, channel, name } => {
                let ports = if *input { &mut s.input_ports } else { &mut s.output_ports };
                let names = &mut ports.entry(device.clone()).or_default().names;
                if names.len() <= *channel { names.resize(channel + 1, String::new()); }
                set(&mut names[*channel], name.clone())
            }
        })
    }
}

pub fn read_profile(text: &str) -> Vec<Audio> {
    let mut sections = HashMap::<String, HashMap<String, &str>>::new();
    let mut section = String::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = name.to_ascii_lowercase();
        } else if (section == "audioconfig" || section.starts_with("alias_"))
            && let Some((key, value)) = line.split_once('=')
        {
            sections.entry(section.clone()).or_default().insert(key.trim().to_ascii_lowercase(), value.trim().trim_matches('"'));
        }
    }
    let Some(config) = sections.get("audioconfig") else { return vec![] };
    let get = |key: &str| config.get(key).copied().unwrap_or_default();
    let number = |key: &str| get(key).parse::<u32>().ok();
    let (host, output, input) = match get("mode") {
        "3" => ("ASIO", get("asio_driver_name"), get("asio_driver_name")),
        "5" => ("WASAPI", get("wasapi_driver_out"), get("wasapi_driver_in")),
        _ => return vec![],
    };
    if output.is_empty() || input.is_empty() { return vec![] }
    let mut choices = vec![Audio::Device { host, output: output.into(), input: input.into() }];
    let asio = host == "ASIO";
    let rate = number(if asio { "asio_srate" } else { "wasapi_srate" }).filter(|v| (8000..=384000).contains(v));
    let buffer = number(if asio { "asio_bsize" } else { "wasapi_bs" }).filter(|v| (16..=65536).contains(v));
    if asio && get("asio_srate_use") == "0" { choices.push(Audio::Rate(None)); }
    else if (!asio || get("asio_srate_use") == "1") && rate.is_some() { choices.push(Audio::Rate(rate)); }
    if asio && get("asio_bsize_use") == "0" { choices.push(Audio::Buffer(None)); }
    else if (!asio || get("asio_bsize_use") == "1") && buffer.is_some() { choices.push(Audio::Buffer(buffer)); }
    for (is_in, side, name) in [(true, "in", input), (false, "out", output)] {
        let device = format!("{host}/{name}");
        let first = if asio { number(&format!("asio_{side}put0")) } else { Some(0) };
        let Some(first) = first.filter(|n| *n < 256) else { continue };
        let end = if asio {
            number(&format!("asio_{side}put1")).and_then(|n| n.checked_add(1))
        } else {
            number(&format!("wasapi_nch_{side}"))
        };
        let Some(end) = end.filter(|v| *v > first && *v <= 256) else { continue };
        let count = end - first;
        choices.push(Audio::Range { device: device.clone(), input: is_in, first: first as u16, count: count as u16 });
        let key = format!("alias_{side}_{}", name.to_ascii_lowercase().replace(' ', "_"));
        if let Some(map) = sections.get(&key) {
            let size = map.get("map_size").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(256);
            for i in 0..size {
                let Some(&alias) = map.get(&format!("name{i}")).filter(|v| !v.is_empty()) else { continue };
                let channel = match map.get(&format!("ch{i}")) {
                    Some(v) => match v.parse::<usize>() { Ok(ch) => ch, Err(_) => continue },
                    None => i,
                };
                if channel < count as usize {
                    choices.push(Audio::Alias { device: device.clone(), input: is_in, channel: channel + first as usize, name: alias.into() });
                }
            }
        }
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asio_timing_ranges_and_aliases_follow_the_physical_channel() {
        let text = "[audioconfig]\nmode=3\nasio_driver_name=\"Studio USB\"\nasio_srate_use=0\nasio_srate=44100\nasio_bsize_use=1\nasio_bsize=64\nasio_input0=0\nasio_input1=3\nasio_output0=0\nasio_output1=1\n[alias_in_Studio_USB]\nmap_size=2\nname0=Guitar\nch0=2\nname1=Skip\nch1=999\n[alias_out_Studio_USB]\nmap_size=1\nname0=Main L";
        let mut s = Settings::default();
        s.audio.sample_rate = Some(96000);
        for entry in read_profile(text) { entry.apply(&mut s, |_, _, _| Some(("out".into(), "in".into()))).unwrap(); }
        assert_eq!(s.audio.sample_rate, None);
        assert_eq!(s.audio.buffer, Some(64));
        assert_eq!(s.input_ports["ASIO/Studio USB"].count, Some(4));
        assert_eq!(s.input_ports["ASIO/Studio USB"].names, ["", "", "Guitar"]);
        assert_eq!(s.output_ports["ASIO/Studio USB"].names, ["Main L"]);
        let mut shifted = Settings::default();
        for entry in read_profile(&text.replace("input0=0", "input0=1")) { entry.apply(&mut shifted, |_, _, _| Some(("o".into(), "i".into()))).unwrap(); }
        let port = &shifted.input_ports["ASIO/Studio USB"];
        assert_eq!(port.range(8), 1..4);
        assert_eq!(port.name(3), Some("Guitar"));
    }

    #[test]
    fn unknown_and_missing_devices_do_not_change_the_audio_setup() {
        assert!(read_profile("[audioconfig]\nmode=4\nasio_driver_name=Unused").is_empty());
        let mut s = Settings::default();
        let choices = read_profile("[audioconfig]\nmode=5\nwasapi_driver_in=Mic\nwasapi_driver_out=Phones\nwasapi_nch_out=2");
        assert!(choices[0].apply(&mut s, |_,_,_| None).is_err());
        assert_eq!(s.audio, Default::default());
        assert_eq!(choices.len(), 2);
    }
}
