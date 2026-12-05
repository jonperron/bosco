# Guide du contributeur — bosco

[English](CONTRIBUTING.md) · Français

Merci de votre intérêt pour bosco, un outil open source (Apache-2.0),
auto-hébergé, qui réunit le travail quotidien d'un engineering manager.

## Environnement

- Node.js 24 ou plus récent, pnpm via corepack (`corepack pnpm`), et la
  chaîne d'outils Rust (le backend est en Rust, sous `crates/`) ;
- cloner puis installer : `pnpm install` ;
- vérification complète (lint, format, types, tests) :

  ```bash
  pnpm lint
  pnpm format:check
  pnpm typecheck
  pnpm test
  ```

- test de bout en bout dans un vrai navigateur (construit l'application,
  servie par l'API) : installer Chromium une fois avec
  `pnpm --filter @bosco/web exec playwright install chromium`, puis lancer
  `pnpm test:e2e` ;

- base de données (Docker) : `docker compose up -d postgres`,
  `cp .env.example .env` (si le port 5432 est pris, changer `POSTGRES_PORT`
  et `DATABASE_URL` ensemble), puis démarrer le serveur (`cargo run -p bosco-api`), qui migre la base, et,
  pour des données de démonstration, lancer `pnpm db:seed` ;
  `pnpm test:integration` lance la suite boîte noire de l'API contre le
  binaire Rust, et `cargo test --workspace` les tests Rust (`pnpm test` ne
  lance que les tests unitaires, sans base). Voir le
  [guide de la base de données](docs/database.fr.md) et, pour se connecter
  en local, le [guide d'authentification](docs/authentication.fr.md) ;
  pour écrire un module, voir le [guide des modules](docs/modules.fr.md) ;

- tout nouveau workspace reprend le même jeu de scripts (`build`, `lint`,
  `test`, `typecheck`), orchestrés par Turborepo.

## Versioning

Les versions sont gérées par [release-please](https://github.com/googleapis/release-please)
: il lit les Conventional Commits fusionnés sur `main` et ouvre une PR de
release qui monte la version et met à jour `CHANGELOG.md` (`fix` → patch,
`feat` → mineure, `!` → majeure, ou mineure tant que la version est
inférieure à 1.0.0). Fusionner cette PR crée le tag de release.

## Commits

- Conventional Commits : `type(scope): résumé`, types `feat`, `fix`, `chore`,
  `refactor`, `test`, `docs` ;
- toute nouvelle dépendance doit être compatible avec la licence
  Apache-2.0 : ni GPL, ni AGPL, ni SSPL.

## Propriété d'un dossier

- une branche par contributeur, ouverte sur `main` ;
- toujours travailler dans son propre worktree ou clone, jamais sur la
  branche courante d'un autre ;
- ne pas merger une PR soi-même : la revue passe d'abord par les
  mainteneurs.

## Charte de collecte des données

Toute contribution qui touche les données personnelles doit respecter la
[charte de collecte des données](docs/data-collection-charter.fr.md).
