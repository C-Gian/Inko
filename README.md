<img src="src-tauri/icons/128x128.png" width="72" alt="">

# Inko

Stampare e scansionare, senza complicazioni. Apri Inko, vedi se la stampante è pronta, trascini un file, premi **Stampa**.

**[Scarica Inko per Windows](https://github.com/C-Gian/Inko/releases/latest/download/Inko-setup.exe)** (Windows 10 e 11, 64 bit)

![Un documento pronto per la stampa](design/schermate/app/documento.png)

<sub>Nell'immagine la stampante è simulata.</sub>

## Installazione

1. Scarica `Inko-setup.exe` e aprilo.
2. Se compare un riquadro blu, "PC protetto da Windows", premi **Ulteriori informazioni** e poi **Esegui comunque**. Succede perché Inko non ha una firma digitale a pagamento.
3. Non serve essere amministratore. Inko si installa solo per il tuo utente.

Per toglierlo: Impostazioni di Windows, App, Inko, Disinstalla.

## Uso

**Stampare.** Trascina un file sul foglio bianco, oppure premi *Scegli un file*. Il foglio che vedi è quello che uscirà. In basso a sinistra ci sono copie, colore, carta e il resto; di solito non serve toccarle.

- File: PDF, JPG, PNG, WEBP e TXT. Word, Excel e PowerPoint funzionano se sul computer c'è Office o LibreOffice; altrimenti salvali prima come PDF.
- Più file insieme diventano un'unica stampa.
- **Fronte/retro.** Se la stampante non lo fa da sola, scegli *Giro io i fogli*: Inko stampa le pagine dispari, ti spiega come rimettere i fogli e stampa le pari. La prima volta prova con due pagine. Se il retro esce capovolto o in ordine inverso, sotto la stessa voce ci sono due correzioni, e Inko le ricorda.

**Scansionare.** L'icona della scansione compare solo se la stampante ha uno scanner utilizzabile. Puoi ritagliare, ruotare, aggiungere pagine e salvare in PDF o JPG. *Stampa copia* fa da fotocopiatrice.

**Tastiera.** `Ctrl+O` apre un file, `Ctrl+P` stampa, le frecce cambiano pagina, `Esc` chiude i pannelli.

**Aggiornamenti.** Impostazioni, *Controlla aggiornamenti*. Le tue scelte restano.

## Problemi comuni

**Non trova la stampante.** Controlla che sia accesa e sulla stessa rete Wi-Fi del computer, non su quella "ospiti". Se la rete ha due nomi, uno a 2.4 e uno a 5 GHz, di solito vanno bene entrambi. Se Windows chiede se Inko può usare la rete, consenti. In alternativa tocca il nome in alto a sinistra, poi *Aggiungi con l'indirizzo*: lo trovi nel menu di rete della stampante.

**La stampante è USB o vecchia.** Installala prima in Windows (Impostazioni, Bluetooth e dispositivi, Stampanti e scanner). Poi compare anche in Inko.

**Dice "Non raggiungibile".** Molte stampanti si spengono da sole. Riaccendila e aspetta un minuto: Inko la ritrova, anche se nel frattempo ha cambiato indirizzo.

**Chiede "È uscito tutto?".** Il collegamento è caduto a metà. Inko non ristampa mai di sua iniziativa, per non sprecare fogli: guarda il vassoio e scegli tu.

**Il livello dell'inchiostro non c'è.** Molte stampanti economiche non lo comunicano. Inko lo dice invece di inventarlo.

**Qualcos'altro.** Impostazioni, Diagnostica, *Copia rapporto*. Il rapporto non contiene documenti, nomi di file o indirizzi.

## Per chi sviluppa

Servono [Node 22 o successivo](https://nodejs.org), [Rust](https://rustup.rs) e i [requisiti di Tauri](https://tauri.app/start/prerequisites/). Poi basta:

```
npm start
```

| Cartella | Contenuto |
| --- | --- |
| `crates/inko-core` | Il motore: ricerca, stampa, scansione, aggiornamenti. Non dipende dall'interfaccia. |
| `crates/inko-sim` | Una multifunzione **simulata**, per le prove. Non fa parte dell'app. |
| `crates/inko-dev` | L'interfaccia vera in un browser, col motore vero e la stampante simulata: `npm run ponte`. |
| `src-tauri` | La finestra dell'app. |
| `ui` | L'interfaccia. |
| `design` | Progetto grafico, regole e schermate. |

Prove del motore: `cargo test -p inko-core`. Contro la stampante virtuale di CUPS: `python3 scripts/prova-ippeveprinter.py`.

Per pubblicare una versione: cambia il numero in `Cargo.toml`, scrivi le novità in `NOVITA.md`, porta tutto su `main`. Il resto lo fa la CI.

Le scelte sono spiegate in [DECISIONI.md](DECISIONI.md), lo stato in [STATO.md](STATO.md).

## Licenze

Inko è distribuito con [licenza MIT](LICENSE). Contiene [PDFium](https://pdfium.googlesource.com/pdfium/) (BSD e Apache 2.0, testi nella cartella `pdfium/licenze` dell'app), il carattere [Bricolage Grotesque](https://github.com/ateliertriay/bricolage) (OFL 1.1) e [DejaVu Sans Mono](https://dejavu-fonts.github.io) per i file di testo.
