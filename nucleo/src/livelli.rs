//! La parte del VU meter che non dipende dalla finestra: scala in decibel,
//! caduta delle barre e del picco, tacche e colori.
//! Chi disegna (GTK, WinUI) e chi misura (GStreamer, Windows) sono fuori.

/// Sotto questo livello la barra è vuota.
const FONDO_DB: f64 = -42.0;
/// Quanto scende la barra, e quanto il picco, a ogni aggiornamento (frazione della scala).
const CADUTA: f64 = 0.06;
const CADUTA_PICCO: f64 = 0.012;
pub const TACCHE: u32 = 32;

#[derive(Clone, Copy, Default)]
pub struct Canale {
    pub barra: f64,
    pub picco: f64,
}

impl Canale {
    /// Sale di scatto, scende piano.
    pub fn muovi(&mut self, livello: f64, picco: f64) {
        self.barra = livello.max(self.barra - CADUTA);
        self.picco = picco.max(self.picco - CADUTA_PICCO).max(self.barra);
    }

    /// Le tacche accese dalla barra.
    pub fn accese(&self) -> u32 {
        (self.barra * f64::from(TACCHE)).round() as u32
    }

    /// La posizione del segno del picco (0 = nessuno).
    pub fn tacca_picco(&self) -> u32 {
        (self.picco * f64::from(TACCHE)).round() as u32
    }
}

/// Decibel (0 = massimo) in frazione della barra.
pub fn frazione(db: f64) -> f64 {
    ((db - FONDO_DB) / -FONDO_DB).clamp(0.0, 1.0)
}

/// Ampiezza lineare (0–1) in frazione della barra.
pub fn da_ampiezza(ampiezza: f64) -> f64 {
    if ampiezza <= 0.0 {
        0.0
    } else {
        frazione(20.0 * ampiezza.log10())
    }
}

/// Il colore (r, g, b da 0 a 1) della tacca `i`: verde, poi giallo, rosso vicino al massimo.
pub fn colore(i: u32) -> (f64, f64, f64) {
    match i * 100 / TACCHE {
        0..65 => (0.36, 0.94, 0.48),
        65..87 => (0.95, 0.82, 0.25),
        _ => (0.95, 0.30, 0.25),
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn scala_e_caduta() {
        assert_eq!(frazione(0.0), 1.0);
        assert_eq!(frazione(-21.0), 0.5);
        assert_eq!(frazione(-90.0), 0.0);
        assert_eq!(da_ampiezza(1.0), 1.0);
        assert_eq!(da_ampiezza(0.0), 0.0);
        let mut c = Canale::default();
        c.muovi(0.8, 0.9);
        assert_eq!((c.barra, c.picco), (0.8, 0.9));
        c.muovi(0.0, 0.0);
        assert!(c.barra < 0.8 && c.barra > 0.7);
        assert!(c.picco > c.barra);
    }
}
