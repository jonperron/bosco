# Sauvegarde et restauration

[English](backup.en.md) · Français

bosco garde tout dans une seule base PostgreSQL : une sauvegarde est donc un
export de cette base. Deux scripts, `scripts/backup.sh` et
`scripts/restore.sh`, le font et le rejouent pour le service `postgres` du
fichier docker compose.

## Ce que contient une sauvegarde

Toute la base du service `postgres` de compose : le schéma `core`, le journal
des migrations, la file de tâches (`bosco_jobs`) et chaque schéma de module
(`module_*`) avec ses données. Une installation que Nest a déjà fait tourner
conserve aussi son ancien schéma `pgboss`, laissé en place et inutilisé. Le script lance `pg_dump --format=custom` dans le
conteneur, avec les valeurs `POSTGRES_*` du conteneur : aucun mot de passe
n'apparaît sur une ligne de commande.

Deux choses n'y sont pas :

- les rôles Postgres, qui sont communs à tout le cluster ;
- le fichier de clé maître (`BOSCO_MASTER_KEY_FILE`).

Sauvegardez le fichier de clé maître à part, et gardez-le loin des exports
(voir
[Sauvegarder la clé maître](crypto-envelope.fr.md#sauvegarder-la-clé-maître)).
Il n'y a pas de clé de récupération : perdre le fichier rend toutes les
notes privées illisibles, et quiconque détient un export et la clé maître lit
toutes les notes.

Après une rotation de la clé maître, gardez l'ancienne clé aussi longtemps
que vous gardez des exports antérieurs à la rotation. L'API refuse de
démarrer avec une clé maître dont l'empreinte ne correspond pas à celle
stockée dans la base : un export d'avant la rotation ne s'ouvre donc qu'avec
la clé d'avant (voir
[Faire tourner la clé maître](crypto-envelope.fr.md#faire-tourner-la-clé-maître)).

## Faire une sauvegarde

```bash
scripts/backup.sh /var/backups/bosco
```

Le script écrit `bosco-YYYYMMDDTHHMMSSZ.dump` (heure UTC) dans le dossier,
qu'il crée au besoin. Le fichier et le dossier sont lisibles par leur seul
propriétaire (`umask 077`). L'export est d'abord écrit dans un fichier
`.partial`, renommé quand `pg_dump` a réussi : un échec ne laisse aucun
export derrière lui. Si un fichier du même nom existe, le script refuse :
attendez une seconde et relancez.

Pour le lancer chaque nuit et garder 30 jours, ajoutez à la crontab d'un
utilisateur autorisé à utiliser docker :

```cron
15 2 * * * /opt/bosco/scripts/backup.sh /var/backups/bosco
45 2 * * * find /var/backups/bosco -name 'bosco-*.dump' -mtime +30 -delete
```

Copiez aussi les exports hors de la machine : une sauvegarde sur le même
disque ne survit pas au disque.

## Restaurer

1. Arrêtez l'application Bosco : `docker compose stop bosco`
   (`bosco-local` en mode local). Laissez `postgres` tourner.
2. Démarrez Postgres si besoin, sur un volume neuf ou existant :
   `docker compose up -d postgres`.
3. Lancez `scripts/restore.sh <export>`.
4. Démarrez l'application avec le fichier de clé maître qui correspond à
   l'export : `docker compose up -d --wait` (ajoutez `bosco-local` en mode
   local).

`restore.sh` refuse une base qui contient déjà des tables : il affiche « not
empty », sort avec le code 1 et ne change rien. `--force` supprime et recrée
d'abord la base. Cela échoue tant qu'un client est connecté : arrêtez donc
l'application, et faites une sauvegarde de l'état courant avant de forcer.
Si la restauration échoue ensuite, la base reste vide : restaurez de nouveau
depuis un bon export.

Le script lit tout l'export avant de rien changer : un fichier tronqué
l'arrête tôt. Il crée ensuite les rôles propriétaires de module manquants
(`NOLOGIN`) et restaure en une seule transaction, en s'arrêtant à la
première erreur. Propriétaires et droits sont conservés comme dans l'export.

Au démarrage, l'API rend leur login et leur mot de passe aux rôles de module,
réapplique leurs droits et exécute les migrations en attente.

## Contraintes

- Restaurez dans une base de même nom (`POSTGRES_DB`) que la source. Les noms
  de rôles de module portent un hachage du nom de la base : sous un autre
  nom, les tables de module restent possédées par des rôles que l'API
  n'utilise pas.
- Ne restaurez que des exports que vous avez faits et gardés lisibles par
  leur seul propriétaire. `pg_restore` s'exécute en superutilisateur
  Postgres et rejoue tout ce que contient l'export.

## Tester une restauration

Une sauvegarde jamais restaurée est un espoir. Testez une restauration
régulièrement, sur une autre machine ou dans un projet compose jetable :

```bash
COMPOSE_PROJECT_NAME=bosco-restore-test POSTGRES_PORT=55432 docker compose up -d postgres
COMPOSE_PROJECT_NAME=bosco-restore-test scripts/restore.sh <export>
```

Démarrez l'application dessus avec la clé maître, vérifiez que les notes
s'ouvrent, puis supprimez le projet avec `docker compose down --volumes`
(avec le même `COMPOSE_PROJECT_NAME`).

Le test automatisé `apps/api/test/backup/backup-restore.integration.test.ts`
couvre l'aller-retour. `pnpm test:integration` le lance, et il demande
docker compose.
