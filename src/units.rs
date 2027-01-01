//! Unit for sizes and speeds, chosen by each account in its preferences.
//! Everywhere else values are bytes: only display and limit input go through here.
use std::future::Future;

use crate::i18n::{Lang, lang};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Units {
    /// "MB" in multiples of 1024, as SABnzbd and Windows show it.
    #[default]
    Usual,
    Binary,
    Decimal,
}

impl Units {
    pub const ALL: [Units; 3] = [Units::Usual, Units::Binary, Units::Decimal];

    pub fn code(self) -> &'static str {
        match self {
            Units::Usual => "usual",
            Units::Binary => "binary",
            Units::Decimal => "decimal",
        }
    }

    pub fn parse(code: &str) -> Option<Units> {
        Self::ALL.into_iter().find(|u| u.code() == code)
    }

    pub fn base(self) -> u32 {
        if self == Units::Decimal { 1000 } else { 1024 }
    }

    /// From byte to peta. MiB and MB are international symbols: the same in every language.
    pub fn symbols(self) -> [&'static str; 6] {
        match (self, lang()) {
            (Units::Usual, Lang::Fr) => ["o", "Ko", "Mo", "Go", "To", "Po"],
            (Units::Usual, _) => ["B", "KB", "MB", "GB", "TB", "PB"],
            (Units::Binary, _) => ["B", "KiB", "MiB", "GiB", "TiB", "PiB"],
            (Units::Decimal, _) => ["B", "kB", "MB", "GB", "TB", "PB"],
        }
    }

    /// Choice label: the symbol and its base, since "MB" alone is ambiguous.
    pub fn label(self) -> String {
        format!("{} ({})", self.symbols()[2], self.base())
    }

    pub fn bytes(self, b: u64) -> String {
        let (base, symbols) = (f64::from(self.base()), self.symbols());
        let (mut v, mut i) = (b as f64, 0);
        // Half a unit before the step: 999.9 KB would round to "1000 KB".
        while v >= base - 0.5 && i < symbols.len() - 1 {
            v /= base;
            i += 1;
        }
        if i == 0 { format!("{b} {}", symbols[0]) } else { format!("{} {}", decimal(v), symbols[i]) }
    }

    pub fn speed(self, bps: u64) -> String {
        format!("{}/s", self.bytes(bps))
    }

    /// Speed typed in the displayed unit (`speed_unit`) → bytes per second.
    pub fn bps_from_mega(self, v: f64) -> u64 {
        (v * f64::from(self.base()).powi(2)).ceil() as u64
    }

    /// The reverse, to fill a form: at most four decimals, enough to fall on the same KiB.
    pub fn speed_input(self, bps: u64) -> String {
        let s = format!("{:.4}", bps as f64 / f64::from(self.base()).powi(2));
        let s = s.trim_end_matches('0').trim_end_matches('.');
        if lang() == Lang::En { s.into() } else { s.replace('.', ",") }
    }

    /// Disk size typed in giga (`tera` false) or tera → bytes.
    pub fn disk_bytes(self, v: f64, tera: bool) -> u64 {
        (v * f64::from(self.base()).powi(if tera { 4 } else { 3 })).round() as u64
    }

    /// The reverse, to fill the form: at most three decimals, and true if it is in tera.
    pub fn disk_input(self, bytes: u64) -> (String, bool) {
        let giga = bytes as f64 / f64::from(self.base()).powi(3);
        let tera = giga >= f64::from(self.base());
        let s = format!("{:.3}", if tera { giga / f64::from(self.base()) } else { giga });
        let s = s.trim_end_matches('0').trim_end_matches('.');
        (if lang() == Lang::En { s.into() } else { s.replace('.', ",") }, tera)
    }

    pub fn speed_unit(self) -> String {
        format!("{}/s", self.symbols()[2])
    }
}

/// Three significant digits, with the language's decimal comma or point. Thresholds apply after rounding: 9.999 gives "10.0".
pub fn decimal(v: f64) -> String {
    let s = if v >= 99.95 {
        format!("{v:.0}")
    } else if v >= 9.995 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    if lang() == Lang::En { s } else { s.replace('.', ",") }
}

tokio::task_local! {
    static CURRENT: Units;
}

pub async fn scope<F: Future>(units: Units, f: F) -> F::Output {
    CURRENT.scope(units, f).await
}

/// Unit of the current request.
pub fn current() -> Units {
    CURRENT.try_with(|u| *u).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;

    #[test]
    fn each_base_recomputes_the_value() {
        let _fr = crate::i18n::french();
        for (units, bytes, want) in [
            (Units::Usual, 512, "512 o"),
            (Units::Binary, 512, "512 B"),
            (Units::Decimal, 512, "512 B"),
            (Units::Usual, 1_979_120_929_996, "1,80 To"),
            (Units::Binary, 1_979_120_929_996, "1,80 TiB"),
            (Units::Decimal, 1_979_120_929_996, "1,98 TB"),
            (Units::Usual, 1000, "1000 o"),
            (Units::Decimal, 1000, "1,00 kB"),
            (Units::Binary, 1 << 30, "1,00 GiB"),
            (Units::Decimal, 1 << 30, "1,07 GB"),
            // Just under the step: move to the next unit instead of showing "1000 kB".
            (Units::Decimal, 999_999, "1,00 MB"),
            (Units::Binary, (1 << 20) - 1, "1,00 MiB"),
            (Units::Decimal, u64::MAX, "18447 PB"),
            (Units::Decimal, 9_999_997, "10,0 MB"),
            (Units::Decimal, 99_990_000, "100 MB"),
        ] {
            assert_eq!(units.bytes(bytes), want, "{units:?} {bytes}");
        }
        assert_eq!(Units::ALL.map(|u| u.speed(44_354_764)), ["42,3 Mo/s", "42,3 MiB/s", "44,4 MB/s"]);
    }

    #[test]
    fn a_typed_speed_reads_back_the_same() {
        for units in Units::ALL {
            for v in [1.0, 2.5, 12.5, 50.0] {
                assert_eq!(units.speed(units.bps_from_mega(v)), format!("{} {}", decimal(v), units.speed_unit()));
            }
        }
        assert_eq!((Units::Binary.bps_from_mega(10.0), Units::Decimal.bps_from_mega(10.0)), (10_485_760, 10_000_000));
    }

    #[test]
    fn a_typed_disk_size_reads_back_the_same() {
        let _fr = crate::i18n::french();
        for units in Units::ALL {
            for (v, tera, text) in
                [(500.0, false, "500"), (2.0, true, "2"), (1.5, true, "1,5"), (14.552, true, "14,552")]
            {
                assert_eq!(units.disk_input(units.disk_bytes(v, tera)), (text.into(), tera), "{units:?}");
            }
        }
        assert_eq!(
            (Units::Usual.disk_bytes(1.0, true), Units::Decimal.disk_bytes(1.0, true)),
            (1 << 40, 1_000_000_000_000)
        );
    }

    #[tokio::test]
    async fn symbols_follow_the_language_only_by_default() {
        let _fr = crate::i18n::french();
        let labels = || Units::ALL.map(Units::label);
        assert_eq!(labels(), ["Mo (1024)", "MiB (1024)", "MB (1000)"]);
        i18n::scope(Lang::En, true, async {
            assert_eq!(labels(), ["MB (1024)", "MiB (1024)", "MB (1000)"]);
            assert_eq!(Units::Decimal.bytes(1_500_000), "1.50 MB");
        })
        .await;
    }
}
