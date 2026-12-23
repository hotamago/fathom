//! What a metric is. Ids are stored in user settings: never rename one.

macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),+ }
        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant),+];
            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }
        }
    };
}

words! {
    /// Where a metric belongs in the menu.
    Group {
        Cpu = "cpu", Memory = "memory", Gpu = "gpu", Network = "network", Storage = "storage",
        Temperature = "temperature", Fan = "fan", Voltage = "voltage", Power = "power", Battery = "battery",
        System = "system",
    }
}

words! {
    /// Unit of the value.
    Kind {
        Percent = "percent", Bytes = "bytes", Rate = "rate", Celsius = "celsius", Rpm = "rpm", Volt = "volt",
        Ampere = "ampere", Watt = "watt", WattHour = "watt-hour", Hertz = "hertz", Seconds = "seconds",
        Load = "load", Ratio = "ratio", Count = "count", BatteryState = "battery-state", Dbm = "dbm",
    }
}

/// Description of one metric. `max`, `warn` and `crit` are NaN when unknown.
#[derive(Debug, Clone)]
pub struct Metric {
    pub id: String,
    pub group: Group,
    pub kind: Kind,
    pub label: String,
    pub device: String,
    pub source: String,
    pub max: f64,
    pub warn: f64,
    pub crit: f64,
}

impl Metric {
    pub fn new(id: impl Into<String>, group: Group, kind: Kind, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            group,
            kind,
            label: label.into(),
            device: String::new(),
            source: String::new(),
            max: f64::NAN,
            warn: f64::NAN,
            crit: f64::NAN,
        }
    }

    pub fn device(mut self, device: impl Into<String>) -> Self {
        self.device = device.into();
        self
    }

    pub fn source(mut self, source: impl Into<String>) -> Self {
        self.source = source.into();
        self
    }

    pub fn max(mut self, max: f64) -> Self {
        self.max = max;
        self
    }

    pub fn limits(mut self, warn: f64, crit: f64) -> Self {
        self.warn = warn;
        self.crit = crit;
        self
    }
}

/// Part of an id: lower case letters, digits and single dashes.
pub fn slug(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_stable_and_clean() {
        assert_eq!(slug("Package id 0"), "package-id-0");
        assert_eq!(slug("+3.3V  (AUX)"), "3-3v-aux");
        assert_eq!(slug("/run/media/me/USB"), "run-media-me-usb");
        assert_eq!(slug("--"), "");
    }
}
