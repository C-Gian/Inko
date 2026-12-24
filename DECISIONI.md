# Decisioni

Le scelte fatte senza chiedere, e il perché.

## Struttura

- **Tauri 2 con Rust, interfaccia in Svelte 5.** Installer piccolo e poca memoria: la finestra usa il motore web già presente in Windows. Svelte aggiunge pochissimo codice.
- **Motore separato dall'interfaccia** (`inko-core`). Espone uno stato e un solo punto d'ingresso, `App::call`. Le parole stanno tutte nell'interfaccia, il motore parla per codici. Si prova intero su Linux.
- **Mac e Linux** non hanno un installer. Il motore e l'app si compilano, ma non sono provati per l'uso.

## Stampa

- **Codice proprio per IPP, HTTP e mDNS** invece di librerie pronte. Serviva sapere con certezza se un solo byte del documento è partito: da lì dipende la regola di non stampare mai due volte.
- **Mai due volte.** Si riprova da soli solo se nessun byte del documento può essere arrivato. Altrimenti l'esito è "incerto" e decide l'utente. Un diario su disco copre anche la chiusura improvvisa.
- **Formati, in ordine:** PWG Raster, URF, PDF, JPEG, tra quelli dichiarati. Il raster per primo perché così l'anteprima e la stampa nascono dallo stesso codice. Se un formato viene rifiutato si passa al successivo.
- **PDFium** disegna i PDF. Il binario viene dal pacchetto `pypdfium2` su PyPI, con SHA-256 fissato in `scripts/pdfium.mjs`.
- **Nessun valore fisso per modello.** Neppure per la Canon: tutto viene da quello che la stampante dichiara.
- **Copie di documenti con più pagine** ripetute da Inko, così escono già in ordine.
- **Fronte/retro manuale:** se le pagine sono dispari, l'ultimo foglio riceve un retro bianco, così nessun foglio resta indietro. Il verso di uscita della carta si legge dalla stampante; se la dichiarazione manca o è sbagliata ci sono due correzioni, che restano memorizzate.
- **Il nome del documento non viene mandato alla stampante:** riceve "Inko" e un numero.
- **Certificati autofirmati** accettati solo per le stampanti in rete locale, che non ne hanno altri.
- **Stampanti di Windows** come riserva, tramite il suo sistema di stampa. Quelle finte (PDF, fax, OneNote) sono nascoste. Se una stampante c'è sia in rete sia in Windows si vede una volta sola e si usa la rete.
- **Ricerca in rete** in tre modi insieme: funzioni di Windows, interrogazione diretta, e se non risponde nessuno un giro degli indirizzi della rete di casa.

- **Invio con connessioni non bloccanti.** Con le scadenze normali, su Windows un invio fermo per carta finita poteva ripetere una parte dei dati e rovinare le pagine. Lo ha scoperto la CI su Windows; c'è una prova dedicata.

## Scansione

- **Una sola passata**, alla qualità scelta, invece di anteprima e poi scansione. Il ritaglio si fa dopo ed è più veloce.
- **La funzione sparisce** se lo scanner non c'è o non è utilizzabile.

## Aggiornamenti e installer

- **Aggiornamento proprio, senza chiavi.** Quello standard di Tauri vuole una chiave privata, che non doveva esserci. Inko legge `aggiornamento.json` dall'ultima Release via HTTPS, scarica l'installer, verifica dimensione e SHA-256 e lo avvia. La sicurezza dipende quindi dall'account GitHub che pubblica.
- **Mai durante una stampa o una scansione:** se ne parte una durante lo scaricamento, l'installazione aspetta.
- **Installer non firmato.** Un certificato costa. Windows mostra un avviso la prima volta, spiegato nel README.
- **Nome fisso `Inko-setup.exe`,** così il collegamento all'ultima versione non cambia mai.
- **Se la prova dell'aggiornamento fallisce** dopo la pubblicazione, la CI declassa la Release: chi ha già Inko non la riceve.
- **Si pubblica solo da `main`,** e solo se il numero in `Cargo.toml` è nuovo. Le prove girano anche sui rami `claude/**`.

## Prove

- **La versione del compilatore è fissata** in `rust-toolchain.toml`: una regola nuova non deve far fallire la CI da sola.
- **La prova su Windows guida la finestra vera** dell'app installata, con le funzioni di controllo di WebView2 attivate solo sulla macchina di prova.
- **Le schermate della CI** sono anche nel registro, ridotte, per poterle guardare senza scaricare nulla.

## Interfaccia

- **Progettata con Claude Design** prima di scrivere codice. Regole e valori in `design/`.
- **La finestra non chiede mai qualcosa che può scoprire da sola:** con una sola stampante in rete, è già scelta.
