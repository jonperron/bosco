# Bosco

Outil open source et auto-hébergé qui réunit le travail quotidien d'un
engineering manager : les personnes, les tâches, les projets et les
métriques d'équipe.

Bosco simplifie la vie des managers ; ce n'est pas un SIRH. Seuls les
managers l'utilisent, chacun en autonomie : les personnes qu'ils encadrent
sont des fiches tenues par le manager, sans compte (un module peut leur servir un
formulaire public à jeton, sans session). Par défaut, bosco tourne en
mode local : un seul manager, sur sa propre machine, sans connexion. Avec
la connexion Google activée, une installation est partagée par toute
l'entreprise : tout compte Google du domaine de l'entreprise (réglé dans le
`.env` par qui déploie) devient manager à sa première connexion. La v0 n'a ni administrateur ni invitation ; un rôle
d'administration viendra avec l'hébergement cloud.

## État

Le socle v0 est en cours de finition : identité, droits, cadre de modules,
chiffrement, export RGPD et packaging. Il n'a toujours aucune
fonctionnalité de management au-delà des modules d'exemple et `career`.

## Installation

Voir le [guide d'installation](docs/install.fr.md)
([english version](docs/install.en.md)). Pour écrire un module, voir le
[guide des modules](docs/modules.fr.md)
([english version](docs/modules.en.md)).

## Développement

```bash
corepack pnpm install
pnpm test        # Vitest, tous les workspaces, via Turborepo
pnpm lint
pnpm format:check
pnpm typecheck
```

Les variables d'environnement de l'API (port, dossier du front à servir,
Swagger UI du contrat à `/api/docs` via `API_DOCS_ENABLED`, désactivé par
défaut, la base de données, obligatoire, et la connexion Google,
facultative : URL publique, client OAuth Google, et le fichier de clé maître
`BOSCO_MASTER_KEY_FILE`, facultatif lui aussi) sont documentées dans
`apps/api/.env.example` ; le mode local et la connexion Google sont décrits
dans le
[guide d'authentification](docs/authentication.fr.md)
([english version](docs/authentication.en.md)), et les clés de chiffrement des
managers dans le [guide du chiffrement](docs/crypto-envelope.fr.md)
([english version](docs/crypto-envelope.en.md)), et la sauvegarde et la
restauration de la base dans le [guide de sauvegarde](docs/backup.fr.md)
([english version](docs/backup.en.md)).

Voir [le guide du contributeur](CONTRIBUTING.md) et la
[charte de collecte des données](docs/data-collection-charter.fr.md)
([english version](docs/data-collection-charter.en.md)).

## Licence

Apache-2.0 — voir [LICENSE](LICENSE).
