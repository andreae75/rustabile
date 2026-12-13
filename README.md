# Rustabile

Un mini lettore musicale per GNOME, scritto in Rust: le funzioni di base dei lettori di una volta, niente di più.

Fa parte di **Rustbox**, una raccolta di programmini in Rust, insieme a [Ferry](https://github.com/andreae75/ferry) (copia e sposta file).

- Trascina file, cartelle o playlist (`.m3u`, `.m3u8`, `.pls`) nella finestra per riempire la coda. Le cartelle vengono esplorate in ordine alfabetico, sottocartelle comprese.
- Radio: il pulsante con la radiolina (icona disegnata apposta, in `data/icons`) accetta l'indirizzo di uno stream o di una playlist online, e mostra il nome della stazione e il brano in onda se la radio li trasmette. Con le radio la barra di avanzamento è grigia, perché non si può andare avanti e indietro.
- Pannello playlist sotto la finestra (si apre e chiude col pulsante a lista): griglia con colonne a scelta (clic destro sull'intestazione: artista, album, numero, titolo, anno, durata, formato, bitrate, nome del file, percorso, dimensione…) lette dai tag dei file, un clic su una riga per far partire il brano, conteggio e "Svuota". Regge anche playlist di migliaia di radio. I file `.cue` si aprono come un elenco di tracce (un disco intero in un solo file audio): ogni traccia parte dal suo punto e la successiva dove finisce quella prima.
- Menu con Preferenze (trascinamento che suona subito o accoda, lingua) e Informazioni. Le preferenze e il volume stanno in `~/.config/rustabile/impostazioni.ini`.
- Sempre in primo piano: tasto destro sul titolo della finestra (o Alt+Spazio) e "Sempre in primo piano", la funzione di GNOME che vale per ogni app.
- Raccolte di radio per genere: incolla nel pulsante radio, o trascina dal browser, il link "raw" di una playlist come quelle di [m3u-radio-music-playlists](https://github.com/junguler/m3u-radio-music-playlists).
- **Canc** (o menu ☰ → "Sposta il brano nel Cestino"): il file del brano in corso va nel Cestino (si recupera da lì), esce dalla playlist e parte il successivo. Se il brano arrivava da una playlist `.m3u`/`.pls` sul disco e quel file è scrivibile, ne toglie anche la riga (con il suo titolo); se non è scrivibile, la playlist resta com'è. Per le radio, le toglie solo dalla playlist di Rustabile.
- **Salta al brano** (J, o menu ☰): scrivi una o più parole del titolo, scegli con le frecce e premi Invio; Esc chiude.
- **VU meter** nel display: due barre, canale sinistro e destro, con il segno del picco.
- **Casuale** e **ripeti la playlist** (pulsanti accanto alla barra, o S e R). In casuale non ripete un brano finché non li ha suonati tutti, e "indietro" ripercorre la strada fatta.
- **Riprendi dove eri**: riaprendo senza file ritrovi playlist, brano e punto (si spegne nelle Preferenze).
- **Tasto destro** su un brano per toglierlo dalla playlist (il file resta), **trascinalo** per spostarlo.
- **Informazioni sul brano** (Ctrl+I, o la piccola "i" nel display): file, audio, tutti i tag e la copertina (quella dentro il file, o `cover.jpg`/`folder.jpg` nella stessa cartella).
- Play / pausa, stop, avanti, indietro (se il brano è avanti più di 3 secondi ricomincia), barra di avanzamento, volume.
- Interfaccia in italiano, inglese, tedesco, spagnolo, francese e portoghese: segue la lingua del desktop, oppure si sceglie nelle Preferenze. Per provarne una al volo: `RUSTABILE_LINGUA=fr rustabile`.
- GTK4 puro, quindi prende il tema di GNOME; l'audio passa da GStreamer, lo stesso motore degli altri lettori di GNOME.

Formati: quelli che GStreamer sa leggere sul sistema (MP3, FLAC, Ogg, Opus, M4A/AAC, WAV…). Le playlist online si leggono tramite GIO, quindi serve `gvfs` (presente di serie su GNOME).

## Scorciatoie

| Azione | Tasti |
|---|---|
| Play / pausa | Spazio, Ctrl+Spazio, tasto Play |
| Stop | Ctrl+. (punto), tasto Stop |
| Brano successivo | Ctrl+→, Alt+→, tasto Avanti |
| Brano precedente | Ctrl+←, Alt+←, tasto Indietro |
| Volume su / giù | Ctrl+↑ / Ctrl+↓ |
| Apri cartella… / Salva playlist… | Ctrl+O / Ctrl+S |
| Salta al brano | J, Ctrl+J |
| Informazioni sul brano (apre e chiude) | Ctrl+I |
| Casuale / ripeti la playlist | S / R |
| Sposta il brano nel Cestino | Canc |
| Come i lettori di una volta | Z indietro · X play · C pausa · V stop · B avanti |

Valgono quando la finestra di Rustabile è attiva; mentre scrivi in un campo di testo i tasti restano al testo. I tasti multimediali della tastiera a finestra non attiva richiedono MPRIS (vedi sotto).

## Compilare

Servono Rust e le librerie di sviluppo di GTK4 e GStreamer (per il VU meter anche `gstreamer1.0-plugins-good`, di solito già presente). Su Ubuntu:

```bash
sudo apt install libgtk-4-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
```

Per provarlo al volo:

```bash
cargo run --release
```

Per installarlo (programma in `~/.local/bin`, lanciatore e icona nel menu delle applicazioni):

```bash
./installa.sh
```

Con `./installa.sh --predefinito` diventa anche il lettore predefinito per i file audio.

## La versione per Windows (WinUI 3)

La cartella `winui/` è una seconda finestra, in Rust con [`windows-reactor`](https://crates.io/crates/windows-reactor) (libreria ancora in anteprima) e l'audio di Windows al posto di GStreamer. Playlist, coda, preferenze e lingue stanno in `nucleo/`, comune alle due.

Servono Rust (MSVC) e il Windows App Runtime 2; niente GTK né GStreamer:

```powershell
cargo run --release -p rustabile-winui
```

Differenze rispetto alla versione GNOME: delle radio non mostra il nome della stazione né il brano in onda, e le preferenze stanno in `%APPDATA%\rustabile\impostazioni.ini`. Il VU meter c'è (i livelli arrivano dal misuratore audio di Windows), come casuale e ripeti (S e R); «Sempre in primo piano» sta nel menu e si ricorda alla riapertura. Per ora mancano «riprendi dove eri», «salta al brano», le informazioni sul brano, la griglia con le durate e il portoghese.

Le prove della parte comune: `cargo test -p rustabile-nucleo`.

## La versione per Mac (AppKit)

Nella cartella `macos/` c'è Rustabile con una finestra nativa del Mac e l'audio di macOS (AVFoundation),
sugli stessi playlist, coda, preferenze e lingue di `nucleo`; le parti comuni delle finestre Mac vengono da
[rustbox](https://github.com/andreae75/rustbox). Servono Rust, gli strumenti da riga di comando di Xcode e `jq`:

```
git switch macos
macos/crea-app.sh        # crea Rustabile.app in ~/Applications/Rustbox
```

- I file del disco suonano con `AVAudioPlayer`, che dà anche il VU meter; radio e formati che lui non apre
  con `AVPlayer` (senza VU meter). OGG e Opus non sono letti da macOS.
- Spazio play/pausa, ← → brano, ↑ ↓ volume, S casuale, R ripeti; nel menu ♪ le stesse cose con ⌘.
- File e cartelle si trascinano nella finestra o sull'icona nel Dock, o si aprono con «Apri con» dal Finder.
- Le preferenze (⌘,) e «sempre in primo piano» (menu Vista) si salvano in `~/Library/Application Support/rustabile/`.
- Non ancora: i tasti multimediali della tastiera e il «In riproduzione» del Centro di Controllo.

## Idee per farlo crescere

- Leggere titolo, artista e copertina dai tag (il crate `lofty`, già usato per le durate) invece di usare il nome del file.
- Comandi multimediali di GNOME e tasti della tastiera anche a finestra non attiva, via MPRIS (crate `mpris-server`).
- Ripetizione e ordine casuale.

## Icona

L'icona (`data/icons/`) è un disegno originale: un ingranaggio color ruggine con una nota musicale. Richiama Rust senza usarne il logo, che è un marchio della Rust Foundation.

Per costruire il pacchetto `.deb` (lo trovi in `dist/`, va fatto sulla versione di Debian o Ubuntu a cui è destinato):

```bash
./pacchetto.sh
```

## Come è scritto

Il codice è scritto con l'aiuto di un'intelligenza artificiale (Claude); le scelte sono di una persona.

## Licenza

MIT: vedi [LICENSE](LICENSE). Fatene quello che volete.
