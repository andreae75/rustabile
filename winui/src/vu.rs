//! I livelli per il VU meter, letti da Windows.
//!
//! Il `MediaPlayer` non li dà: li chiediamo al misuratore della nostra sessione
//! audio (WASAPI), lo stesso che usa il mixer di Windows. Mostra il picco di
//! ogni canale di quello che sta uscendo dalle casse, senza ritardi.

use rustabile_nucleo::livelli::{Canale, da_ampiezza};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator,
    eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::core::{Interface, Result};

#[derive(Default)]
pub struct Livelli {
    misuratore: Option<IAudioMeterInformation>,
    pub canali: [Canale; 2],
}

/// Il misuratore della sessione audio di questo programma, se Windows ne ha già aperta una.
fn cerca_misuratore() -> Result<Option<IAudioMeterInformation>> {
    unsafe {
        let enumeratore: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let uscita = enumeratore.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let gestore: IAudioSessionManager2 = uscita.Activate(CLSCTX_ALL, None)?;
        let sessioni = gestore.GetSessionEnumerator()?;
        let nostro = GetCurrentProcessId();
        for i in 0..sessioni.GetCount()? {
            let sessione = sessioni.GetSession(i)?;
            let Ok(dettagli) = sessione.cast::<IAudioSessionControl2>() else {
                continue;
            };
            if dettagli.GetProcessId() == Ok(nostro) {
                return Ok(sessione.cast::<IAudioMeterInformation>().ok());
            }
        }
        Ok(None)
    }
}

impl Livelli {
    /// Cambio di brano o di dispositivo: la sessione si cerca di nuovo.
    pub fn dimentica(&mut self) {
        self.misuratore = None;
    }

    /// Un passo dell'animazione. Restituisce `true` se qualcosa si è mosso.
    pub fn passo(&mut self, suona: bool) -> bool {
        let mut picchi = [0.0f32; 2];
        if suona {
            if self.misuratore.is_none() {
                self.misuratore = cerca_misuratore().ok().flatten();
            }
            if let Some(m) = &self.misuratore {
                // Un file mono muove tutte e due le barre.
                let letto = unsafe { m.GetChannelsPeakValues(&mut picchi) };
                if letto.is_err() {
                    picchi = unsafe { m.GetPeakValue() }.map_or([0.0; 2], |p| [p; 2]);
                    self.misuratore = None;
                }
            }
        }
        let prima = self.canali.map(|c| (c.barra, c.picco));
        for (canale, picco) in self.canali.iter_mut().zip(picchi) {
            let livello = da_ampiezza(f64::from(picco));
            canale.muovi(livello, livello);
        }
        self.canali.map(|c| (c.barra, c.picco)) != prima
    }
}
