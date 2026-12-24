//! Movimento davanti a una webcam, dalle immagini JPEG che manda già.
//!
//! Tre volte al secondo l'immagine si decodifica a un ottavo della misura
//! (costa quanto una miniatura), si riduce a una griglia di 64 × 36 riquadri
//! e si confronta con uno sfondo che si aggiorna piano. Il cambio di luce di
//! tutta la scena non conta come movimento.

use std::time::{Duration, Instant};

const W: usize = 64;
const H: usize = 36;

/// Quanto deve muoversi: 1 poco sensibile, 2 normale, 3 molto.
pub fn threshold(level: u8) -> f32 {
    match level {
        0 | 1 => 0.04,
        2 => 0.012,
        _ => 0.004,
    }
}

pub struct Motion {
    share: f32,
    back: Vec<f32>,
    next: Instant,
    /// Immagini non leggibili di fila.
    pub bad: u32,
}

impl Motion {
    pub fn new(level: u8) -> Self {
        Self { share: threshold(level), back: Vec::new(), next: Instant::now(), bad: 0 }
    }

    /// `true` se rispetto allo sfondo qualcosa si è mosso. Fuori dal turno
    /// (un controllo ogni 330 ms) risponde subito `false`.
    pub fn look(&mut self, jpeg: &[u8]) -> bool {
        if Instant::now() < self.next {
            return false;
        }
        self.next = Instant::now() + Duration::from_millis(330);
        match grid(jpeg) {
            Some(g) => {
                self.bad = 0;
                self.compare(&g)
            }
            None => {
                self.bad += 1;
                false
            }
        }
    }

    fn compare(&mut self, now: &[f32]) -> bool {
        if self.back.len() != now.len() {
            self.back = now.to_vec();
            return false;
        }
        let mut d: Vec<f32> = now.iter().zip(&self.back).map(|(a, b)| a - b).collect();
        // La differenza di mezzo è il cambio di luce di tutta la scena.
        let mut s = d.clone();
        s.sort_by(f32::total_cmp);
        let light = s[s.len() / 2];
        d.iter_mut().for_each(|x| *x -= light);
        let moved = d.iter().filter(|x| x.abs() > 14.0).count() as f32 / d.len() as f32;
        // Mezza scena cambiata di colpo: luce accesa o webcam spostata, si
        // riparte da qui (ma è comunque qualcosa che succede).
        let k = if moved > 0.5 { 1.0 } else { 0.12 };
        self.back.iter_mut().zip(now).for_each(|(b, n)| *b += (n - *b) * k);
        moved >= self.share
    }
}

/// Luminosità media dei riquadri.
fn grid(jpeg: &[u8]) -> Option<Vec<f32>> {
    let mut d = jpeg_decoder::Decoder::new(jpeg);
    d.set_max_decoding_buffer_size(64 << 20);
    d.scale(W as u16 * 2, H as u16 * 2).ok()?;
    let px = d.decode().ok()?;
    let i = d.info()?;
    let (w, h) = (usize::from(i.width), usize::from(i.height));
    let n = match i.pixel_format {
        jpeg_decoder::PixelFormat::L8 => 1,
        jpeg_decoder::PixelFormat::RGB24 => 3,
        _ => return None,
    };
    if w < W || h < H || px.len() < w * h * n {
        return None;
    }
    let (mut sum, mut cnt) = (vec![0f32; W * H], vec![0u32; W * H]);
    for y in 0..h {
        for x in 0..w {
            let p = (y * w + x) * n;
            // Il verde basta: è quasi tutta la luminosità.
            let c = (y * H / h) * W + x * W / w;
            sum[c] += f32::from(px[p + usize::from(n == 3)]);
            cnt[c] += 1;
        }
    }
    Some(sum.iter().zip(cnt).map(|(s, c)| s / c.max(1) as f32).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Scena con rumore, luce regolabile e un oggetto di `size` pixel.
    pub(crate) fn scene(light: i32, at: Option<(usize, usize)>, seed: u32) -> Vec<u8> {
        let (w, h) = (640usize, 360usize);
        let mut r = seed;
        let mut px = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (r >> 28) as i32 - 8;
                let hit = at.is_some_and(|(ax, ay)| x >= ax && x < ax + 60 && y >= ay && y < ay + 90);
                let v = if hit { 30 } else { 90 + (x / 8) as i32 };
                px.extend([(v + light + noise).clamp(0, 255) as u8; 3]);
            }
        }
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 75).encode(&px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
        out
    }

    #[test]
    fn sees_movement_not_light_or_noise() {
        let mut m = Motion::new(2);
        let mut see = |j: &[u8]| m.compare(&grid(j).unwrap());
        assert!(!see(&scene(0, None, 1)));
        for i in 2..8 {
            assert!(!see(&scene(0, None, i)), "rumore preso per movimento");
        }
        // Passa una nuvola: tutta la scena più scura.
        for i in 0..6 {
            assert!(!see(&scene(-i * 6, None, 20 + i as u32)), "luce presa per movimento");
        }
        assert!(see(&scene(-30, Some((200, 100)), 40)));
        assert!(see(&scene(-30, Some((260, 100)), 41)));
        assert!(grid(b"non e' un'immagine").is_none());
        // Poco sensibile: lo stesso oggetto resta sotto la soglia.
        let mut low = Motion::new(1);
        assert!(!low.compare(&grid(&scene(0, None, 1)).unwrap()));
        assert!(!low.compare(&grid(&scene(0, Some((200, 100)), 2)).unwrap()));
    }
}
