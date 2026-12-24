# Stato

Aggiornato il 24 dicembre 2026.

## Fatto

- Motore di stampa: ricerca in rete, capacità, conversione, invio, coda, annullamento, fronte/retro guidato, ripresa dopo carta finita, esito incerto.
- Stato e problemi, Diagnostica con "Copia rapporto".
- Interfaccia completa in italiano e inglese, scura e chiara. Tre giri di revisione delle schermate.
- Scansione in rete, con WIA come riserva.
- Installer, aggiornamento dalle Release, CI in `.github/workflows/inko.yml`.

## In corso

- Pubblicazione della 1.0.0 e prova dell’aggiornamento con la 1.0.1.

## Prossimo passo

1. 1.0.0 pubblicata.
2. 1.0.1 e 1.0.2: la CI prova ogni volta l’aggiornamento vero dalla versione precedente.
3. Prova a casa con la Canon ([PROVA-A-CASA.md](PROVA-A-CASA.md)): può farla solo il proprietario.

## Provato solo in simulazione

Stampa e scansione su una multifunzione vera, in particolare la Canon TS3752i. Il simulatore (`crates/inko-sim`) e la stampante virtuale di CUPS non dicono nulla su come una stampante reale interpreta margini, carta e colori.
