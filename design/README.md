# Il progetto grafico di Inko

Schermate di progetto in `schermate/`, sorgenti in `canvas/`, schermate dell'app vera in `schermate/app/` (con una stampante **simulata**, anche se porta il nome di una Canon). I valori che usa l'app stanno in un solo posto: [`ui/src/tokens.css`](../ui/src/tokens.css).

## L'idea

Un foglio vero, appoggiato a una fessura. Il documento non è un'icona in un elenco: è il foglio, con le sue proporzioni, i suoi margini e i suoi colori, come uscirà. Quando si stampa il foglio scende nella fessura seguendo l'avanzamento reale; quando ha finito risale con il segno di stampato. Quando si trascina un file, l'inchiostro si allarga sul foglio dal punto in cui arriva.

Intorno ci sono solo inchiostro e carta. I colori sono i tre inchiostri di una cartuccia, e ognuno vuol dire una cosa sola:

| Inchiostro | Significato | Scuro | Chiaro |
| --- | --- | --- | --- |
| Ciano | Pronta, in corso, azione principale | `#2CB8E6` | `#00769E` |
| Giallo | Serve una mano | `#F5C518` | `#7A5B00` |
| Magenta | Problema, o azione che elimina | `#FF5C9E` | `#B8155D` |

Fondo `#12151C` (scuro) e `#E3E7EC` (chiaro), carta `#F4F6F8` e `#FFFFFF`. I testi superano il contrasto 4,5:1 in entrambi i temi.

## Regole

1. **Una parola dice tutto.** In alto a sinistra c'è lo stato, grande, con una goccia. È sempre qualcosa che la stampante ha comunicato davvero.
2. **Un'azione principale per schermata**, in basso a destra, sempre nello stesso posto.
3. **Le opzioni sono chiuse** e riassunte in una riga: "1 copia, A4, A colori". Si aprono in un pannello, con le meno usate al secondo livello. Si vedono solo quelle che la stampante sa fare.
4. **I problemi si spiegano accanto al foglio**, con un titolo che dice cosa fare, non cosa è successo.
5. **Niente gergo.** Mai "driver", "porta", "protocollo", codici d'errore.
6. **Il movimento informa.** Dura tra 150 e 400 millisecondi, tranne il foglio, che segue la stampa. Se Windows chiede meno animazioni, spariscono.
7. **Tutto con la tastiera.** Bersagli di almeno 44 pixel, contorno di selezione sempre visibile.
8. **Da 420 × 560 in su.** Sotto i 560 pixel di spazio per il foglio, le parole passano sopra invece che di fianco.

## Carattere

Bricolage Grotesque, variabile. Ha un disegno irregolare da stampa tipografica che si nota nei titoli e sparisce nei testi piccoli. Stato 45 px, titoli 26-29 px, testo 15 px, note 13,5 px. Pesi 400, 500 e 600.

## Logo

Una "i": il punto è una goccia di inchiostro, l'asta è un foglio con l'angolo piegato. Sorgente in `src-tauri/icons/inko.svg`.
