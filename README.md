# Sources Aidoku

Sources personnelles pour [Aidoku](https://github.com/Aidoku/Aidoku), sans lien avec les sites ni avec l'application.

Pour les recevoir avec leurs mises à jour, ajouter cette adresse dans Paramètres > Listes de sources :

```
https://raw.githubusercontent.com/Wanis0/manga-sources/main/liste/index.min.json
```

## Modifier une source

```bash
cargo install --git https://github.com/Aidoku/aidoku-rs aidoku-cli aidoku-test-runner
```

1. Modifier la source, puis la tester sur le vrai site avec `cargo test`. Certains tests échouent
   sur le vrai site, quand sa protection refuse l'outil de test.
2. Augmenter `version` dans `res/source.json`.
3. Lancer `./publier.sh`, puis enregistrer et envoyer les changements.

## Licence

Apache 2.0. Le fonctionnement des sites a été repris des extensions de
[Keiyoushi](https://github.com/keiyoushi/extensions-source), sous la même licence.
