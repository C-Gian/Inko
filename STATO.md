# Stato

Aggiornato il 24 dicembre 2026.

## Fatto

- Motore di stampa: ricerca in rete, capacità, conversione, invio, coda, annullamento, fronte/retro guidato, ripresa dopo carta finita, esito incerto.
- Stato e problemi, Diagnostica con "Copia rapporto".
- Interfaccia completa in italiano e inglese, scura e chiara. Tre giri di revisione delle schermate.
- Scansione in rete, con WIA come riserva.
- Installer e Release: pubblicate da sole dalla CI (`.github/workflows/inko.yml`).
- Aggiornamento provato davvero su Windows, da 1.0.0 a 1.0.1, con il pulsante dell'app. La prova si ripete a ogni nuova versione.

## Misure su Windows (macchina della CI)

| | |
| --- | --- |
| Installer | 8,1 MB |
| Spazio occupato | 18 MB |
| Avvio | da 0,5 a 1,2 secondi |
| Primissimo avvio | da 7 a 15 secondi: Windows prepara il motore web |
| Memoria | 5,5 MB l'app, circa 100 MB la finestra web |

## In corso

Niente.

## Prossimo passo

Prova a casa con la Canon ([PROVA-A-CASA.md](PROVA-A-CASA.md)). Può farla solo il proprietario: con il rapporto della Diagnostica si correggono i problemi reali.

## Provato solo in simulazione

- Stampa in rete e scansione: con il simulatore `crates/inko-sim` e, per la stampa, con la stampante virtuale di CUPS. Non dicono nulla su come una stampante reale tratta margini, carta e colori.
- Stampanti installate in Windows: con "Microsoft Print to PDF" e un driver PCL generico, senza una stampante collegata.

## Mai provato

- Scansione con WIA: nella CI non c'è uno scanner.
- Conversione con Microsoft Office: nella CI non c'è. Con LibreOffice è provata su Linux.
- Windows 10: la CI usa Windows Server 2025, simile a Windows 11.
