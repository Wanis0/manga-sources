# Sources Aidoku

Sources personnelles pour [Aidoku](https://github.com/Aidoku/Aidoku), sans lien avec les sites ni avec l'application.

Pour les recevoir avec leurs mises à jour, ajouter cette adresse dans Paramètres > Listes de sources :

```
https://raw.githubusercontent.com/Wanis0/manga-sources/main/liste/index.min.json
```

| Source | Site | Langue |
| --- | --- | --- |
| `fr.animesama` | anime-sama.tv (scans uniquement) | français |
| `fr.astralmanga` | astral-manga.fr (sans les romans) | français |
| `fr.lelscanvf` | lelscanfr.com | français |
| `fr.scantradunion` | scantrad-union.com | français |
| `fr.scanvf` | scan-vf.net | français |
| `en.manga18club` | manga18.club (adulte) | anglais |
| `en.omegascans` | omegascans.org (adulte, sans les romans) | anglais |

## Modifier une source

```bash
cargo install --git https://github.com/Aidoku/aidoku-rs aidoku-cli aidoku-test-runner
```

1. Modifier la source, puis la tester sur le vrai site avec `cargo test`. Les tests de `en.manga18club` échouent
   sur le vrai site, car sa protection refuse l'outil de test. Ceux de `fr.lelscanvf` utilisent des pages d'exemple,
   pour la même raison.
2. Augmenter `version` dans `res/source.json`.
3. Lancer `./publier.sh`, puis enregistrer et envoyer les changements.

## Licence

Apache 2.0. Le fonctionnement des sites a été repris des extensions de
[Keiyoushi](https://github.com/keiyoushi/extensions-source), sous la même licence.
