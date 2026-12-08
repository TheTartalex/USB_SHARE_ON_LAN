//! Tempo monotono in millisecondi. L'arbitro non legge mai l'orologio da sé:
//! riceve sempre `now` dall'esterno, così è deterministico e testabile.

use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Istante monotono, in millisecondi da un'origine arbitraria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct Millis(pub u64);

impl Millis {
    pub fn plus(self, d: Dur) -> Millis {
        Millis(self.0.saturating_add(d.0))
    }
    /// Tempo trascorso da `earlier` a `self` (zero se `earlier` è nel futuro).
    pub fn since(self, earlier: Millis) -> Dur {
        Dur(self.0.saturating_sub(earlier.0))
    }
}

/// Durata in millisecondi, serializzata come numero di secondi nei file di
/// impostazioni (più leggibile per chi li apre a mano).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Dur(pub u64);

impl Dur {
    pub const ZERO: Dur = Dur(0);
    pub const fn secs(s: u64) -> Dur {
        Dur(s * 1000)
    }
    pub const fn mins(m: u64) -> Dur {
        Dur(m * 60_000)
    }
    pub const fn ms(ms: u64) -> Dur {
        Dur(ms)
    }
    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / 1000.0
    }
    pub fn half(self) -> Dur {
        Dur(self.0 / 2)
    }
}

impl Serialize for Dur {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_f64(self.as_secs_f64())
    }
}

impl<'de> Deserialize<'de> for Dur {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let secs = f64::deserialize(d)?;
        if !(secs.is_finite() && secs >= 0.0) {
            return Err(serde::de::Error::custom(crate::tr!("durata non valida", "invalid duration")));
        }
        Ok(Dur((secs * 1000.0).round() as u64))
    }
}

/// Orologio reale per il servizio.
#[derive(Debug, Clone)]
pub struct Clock {
    origin: Instant,
}

impl Default for Clock {
    fn default() -> Self {
        Self { origin: Instant::now() }
    }
}

impl Clock {
    pub fn now(&self) -> Millis {
        Millis(self.origin.elapsed().as_millis() as u64)
    }
}

/// Ora attuale UTC in formato RFC 3339 ("2026-12-08T17:05:00Z").
pub fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    rfc3339(secs)
}

/// Secondi dal 1970 → RFC 3339 UTC (algoritmo dei giorni civili di H. Hinnant).
pub fn rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod rfc_tests {
    #[test]
    fn dates() {
        assert_eq!(super::rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(super::rfc3339(1_796_750_164), "2026-12-08T17:16:04Z");
        assert_eq!(super::rfc3339(951_782_400), "2000-02-29T00:00:00Z");
    }
}
