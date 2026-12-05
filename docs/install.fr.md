# Installer bosco

[English](install.en.md) · Français

bosco est une image Docker (l'API, un binaire Rust, qui sert aussi
l'application web et migre la base au démarrage) plus PostgreSQL, démarrés tous deux par docker
compose. Il y a deux façons de le faire tourner :

- Mode Google : une installation partagée par une entreprise. Service
  compose `bosco`, démarré par un simple `docker compose up`.
- Mode local : un manager sur sa propre machine Linux, sans connexion.
  Service compose `bosco-local`, profil `local`, `network_mode: host`.

Choisissez le mode une fois par installation : en changer ensuite rend les
comptes de l'autre mode inaccessibles (voir le
[guide d'authentification](authentication.fr.md#mise-à-jour)).

## Prérequis

- Docker Engine avec le plugin compose v2 (`docker compose version`), git
  et openssl.
- Un accès réseau pour construire. L'image est construite depuis le dépôt
  cloné et étiquetée `bosco:local` ; il n'y a pas d'image publiée. La
  première construction télécharge les dépendances et dure plusieurs
  minutes.
- Mode local : un hôte Linux utilisé par une seule personne. Le réseau de
  l'hôte est utilisé : avec Docker Desktop sur macOS ou Windows, le port
  serait ouvert dans sa machine virtuelle.
- Mode Google : un domaine Google Workspace, un nom DNS et un reverse proxy
  TLS devant le port publié.

## Récupérer le code

```bash
git clone https://github.com/jonperron/bosco.git
cd bosco
```

## Configurer

```bash
cp .env.example .env
```

Puis éditez `.env` :

- `POSTGRES_PASSWORD` : mot de passe de la base du Postgres de compose,
  `bosco` par défaut. Changez-le sur une installation partagée : la valeur
  par défaut laisse entrer tout utilisateur de la machine par le port de
  bouclage. Lettres et chiffres uniquement (il entre dans une URL de
  connexion). Réglez-le avant le premier démarrage : Postgres garde le
  premier.
- `POSTGRES_PORT` : port de bouclage de Postgres sur l'hôte (5432).
  Changez-le s'il est pris.
- `BOSCO_MASTER_KEY_PATH` : chemin sur l'hôte du fichier de clé maître,
  `./master-key` par défaut (ignoré par git et par docker).
- `BOSCO_PUBLISH` (mode Google) : adresse et port sur lesquels
  l'application est publiée, `127.0.0.1:3000` par défaut, pour un reverse
  proxy sur la même machine.
- `TRUSTED_PROXIES` (facultatif) : IP ou plages CIDR séparées par des
  virgules (IPv4 et IPv6 ; une entrée IPv4-mappée se lit comme IPv4) des
  reverse proxies dont le `X-Forwarded-For` est cru, voir
  [Connexion Google](#connexion-google-mode-google). Non défini : aucun pair
  n'est cru. Une entrée invalide arrête le démarrage avec un message qui la
  nomme.
- `PUBLIC_URL`, `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` et
  `GOOGLE_WORKSPACE_DOMAIN` (mode Google) : les quatre sont obligatoires.
  `PUBLIC_URL` est l'origine https publique, sans chemin (http simple
  seulement sur localhost). Le mode local refuse de démarrer tant que l'une
  d'elles est définie.
- `PORT` (mode local) : l'application écoute sur `127.0.0.1:PORT`, 3000 par
  défaut.
- `BOSCO_CURRENCY` : la devise unique de l'installation pour les montants
  (budgets de formation), un code ISO 4217 en capitales, `EUR` par défaut.
  L'API refuse de démarrer avec autre chose.
- `BOSCO_MODULES` : modules à activer (voir
  [Activer des modules](#activer-des-modules)).
- Rétention, appliquée par une purge quotidienne à 03:00 UTC (une exécution
  par installation). Les durées sont des nombres entiers de jours de 1 à 9999. Chaque catégorie écrit une entrée `purge` dans le journal d'audit
  (sans acteur, avec des comptes seulement) :
  - `AUDIT_LOG_RETENTION_DAYS` : les entrées d'audit plus anciennes sont
    supprimées. 365 par défaut, `off` les conserve.
  - `DEPARTED_PEOPLE_RETENTION_DAYS` : désactivée par défaut. Une personne
    créée avant la date limite, sans compte, sans rapport direct actuel, sans
    équipe possédée et sans rattachement à un manager en cours ou terminé
    depuis la date limite, est effacée entièrement (socle et tous les
    modules, activés ou non, comme un effacement RGPD). Les personnes
    ignorées sont comptées par motif dans l'entrée d'audit.
  - `MODULE_RETENTION_DAYS` : `<module>:<jours>,...`, aucune par défaut.
    Lance le hook `purge` du module (voir [le guide des
    modules](modules.fr.md)). L'API refuse de démarrer si un module nommé n'a
    pas de hook ; `example-notes` et `career` n'en ont pas, car leurs notes
    de 1:1 et parcours de carrière ne sont pas bornés dans le temps.
  - `JOB_RETENTION_DAYS` : jours de conservation des jobs terminés dans la
    file, 7 par défaut, ne peut pas être `off` (les données des jobs
    désignent des personnes par identifiant).
  - `SMTP_URL` et `SMTP_FROM` : facultatives, à définir ensemble ou pas du
    tout. Le relais par lequel les modules envoient des e-mails (droit
    `mail`). TLS uniquement : `smtps://` ou `smtp://...?tls=required` ;
    `smtp://` en clair seulement vers un relais en boucle locale.
    Encodez en pourcentage l'utilisateur et le mot de passe de l'URL. L'API
    refuse de démarrer si un module activé déclare `mail` et qu'elles sont
    absentes.

Mise à jour : une installation existante commence à supprimer les entrées
d'audit de plus de 365 jours à la prochaine purge. Définissez
`AUDIT_LOG_RETENTION_DAYS=off` pour les garder.

Autres remarques :

- Toute variable de `apps/api/.env.example` définie dans `.env` atteint le
  conteneur, par exemple `ONE_ON_ONE_SHARING`.
- `DATABASE_URL` dans `.env` ne sert qu'au développement : les conteneurs
  construisent la leur à partir des valeurs `POSTGRES_*`.
- `API_DOCS_ENABLED=true` sert le JSON OpenAPI à `/api/docs-json` ; l'image
  n'a pas de page Swagger UI à `/api/docs`.
- Le point d'entrée de l'image est le binaire `bosco-api` : un `command:`
  compose ou `docker run bosco <args>` lui passe donc ses arguments (par
  exemple `rotate-master-key`, voir le [guide crypto](crypto-envelope.fr.md)).
  L'image n'a pas de shell.
- Facultatif : `COMPOSE_PROJECT_NAME` nomme le projet compose, utile pour
  lancer une installation de test à côté d'une autre.

## Clé maître

Depuis le dossier du dépôt :

```bash
openssl rand -base64 32 > master-key
chmod 400 master-key
```

Le conteneur tourne sous l'uid 1000 et doit lire le fichier : si `id -u`
n'affiche pas 1000, lancez aussi `sudo chown 1000 master-key`. Il est monté
en lecture seule dans `/run/secrets/bosco-master-key`.

Sauvegardez-la dès maintenant, à part des exports de la base (voir
[Sauvegarder la clé maître](crypto-envelope.fr.md#sauvegarder-la-clé-maître)
et le [guide de sauvegarde](backup.fr.md)). Il n'y a pas de clé de
récupération : perdre le fichier rend toutes les notes privées illisibles,
et qui détient un export et la clé lit toutes les notes.

## Connexion Google (mode Google)

Créez le client OAuth comme décrit dans
[Créer le client OAuth Google](authentication.fr.md#créer-le-client-oauth-google),
avec l'URI de redirection `<PUBLIC_URL>/api/auth/callback`. Placez devant
`BOSCO_PUBLISH` un reverse proxy TLS qui sert `PUBLIC_URL`. Le proxy doit
ajouter à `X-Forwarded-For` ou l'écraser (nginx :
`proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`, Caddy le fait
par défaut). Une seule couche de proxy est prise en charge : la limite par IP
des routes publiques de module lit le dernier saut, et seulement si le pair
TCP est dans `TRUSTED_PROXIES`. Sans ce réglage, aucun pair n'est cru (boucle
locale comprise) et tous les clients publics partagent une seule fenêtre.

Avec le service compose `bosco`, un proxy sur l'hôte atteint le conteneur
depuis la passerelle du réseau compose. Cherchez-la, et faites-lui confiance :

```bash
docker network inspect bosco_default --format '{{(index .IPAM.Config 0).Gateway}}'
# .env
TRUSTED_PROXIES=172.19.0.1/32
```

La passerelle change si le réseau est recréé : revérifiez après
`docker compose down`. Tout processus de la machine qui se connecte au port
publié arrive aussi depuis cette passerelle et pourrait choisir son adresse :
gardez `BOSCO_PUBLISH` sur `127.0.0.1`. Pour un conteneur proxy sur le réseau
compose, faites confiance à sa propre adresse, fixe seulement si vous la
posez avec `ipv4_address`.

## Démarrer

Mode Google :

```bash
docker compose up -d --build --wait
```

Cela démarre `postgres`, puis `bosco`. `--build` construit l'image depuis le
dépôt : sans lui, compose réutilise toute image `bosco:local` existante,
même ancienne. `--wait` rend la main quand les deux sont sains et échoue si
l'un devient défaillant.

Mode local :

```bash
docker compose up -d --build --wait bosco-local
```

Nommer le service active son profil. Cela démarre `postgres` et
`bosco-local`. Ne le démarrez jamais avec les variables Google définies,
jamais derrière un proxy, et n'exposez jamais le port au-delà de 127.0.0.1.
Un seul mode à la fois : les deux utilisent le port 3000 par défaut.

## Vérifier

`docker compose ps` affiche `(healthy)` sur `postgres` et sur `bosco` (ou
`bosco-local`). Puis :

```bash
curl http://127.0.0.1:3000/api/health
```

Il répond `{"status":"ok","version":"...","uptimeSeconds":...}` (sur le port
de `BOSCO_PUBLISH` en mode Google, sur `PORT` en mode local). Le healthcheck
de l'image interroge cette route. En mode local,
`curl http://127.0.0.1:3000/api/auth/me` renvoie le manager implicite avec
`"mode": "local"`.

## Première connexion

- Mode Google : ouvrez `PUBLIC_URL` et connectez-vous avec un compte du
  domaine Workspace. Il devient manager à sa première connexion : pas
  d'administrateur, pas d'invitation.
- Mode local : ouvrez http://127.0.0.1:3000 sur la machine. Le panneau du
  compte affiche « Vous travaillez en tant que Local manager (mode
  local) ».

## Activer des modules

Renseignez `BOSCO_MODULES=example-notes` dans `.env` (liste séparée par des
virgules ; l'image embarque `example-notes` et `career`), puis relancez le
même `up` sans `--build` : `docker compose up -d --wait` (ajoutez
`bosco-local` en mode local). Compose recrée le conteneur de l'application
avec la nouvelle valeur, et au démarrage elle crée le rôle et le schéma
`module_<nom>` du module. Un nom inconnu arrête l'application. Désactiver un
module conserve ses données.

Les modules sont du code maison de confiance ; lisez d'abord le modèle de
menace du [guide des modules](modules.fr.md), y compris le conseil
`REVOKE CONNECT` pour un cluster Postgres partagé.

## Mettre à jour

1. Faites une sauvegarde avec `scripts/backup.sh` (voir le
   [guide de sauvegarde](backup.fr.md)).
2. Lisez `CHANGELOG.md` pour les changements du `.env`.
3. Lancez `git pull`, puis `docker compose up -d --build --wait` (ajoutez
   `bosco-local` en mode local).

Les migrations s'exécutent au démarrage, avant que l'application n'écoute.

### Passer de l'image Node à l'image Rust

Aucun changement du `.env` n'est nécessaire : l'API Rust lit les mêmes
variables, avec les mêmes valeurs par défaut.

1. Arrêtez l'ancien conteneur et laissez d'abord finir ses tâches en cours :
   les tâches encore en attente dans pg-boss ne sont pas copiées dans la
   nouvelle file.
2. Démarrez la nouvelle image comme ci-dessus. Sur une base migrée par Nest,
   le premier démarrage note comme appliquées les migrations du journal de
   Drizzle (`drizzle.__drizzle_migrations`), sans les exécuter, puis
   applique les plus récentes. La table de Drizzle n'est pas touchée.
3. L'ancien schéma `pgboss` reste en place, inutilisé. La nouvelle file est
   dans `bosco_jobs`.
4. La purge de rétention quotidienne est planifiée au premier démarrage pour
   le prochain 03:00 UTC : une purge que Nest n'avait pas encore faite
   s'exécute alors, pas tout de suite.

### Revenir en arrière

Redéployez l'image Nest que vous utilisiez avant (checkout précédent, puis
`docker compose up -d --build --wait`). Le schéma est inchangé, le journal de
Drizzle intact, et les sessions et notes chiffrées sont lisibles par les
deux. Limites :

- Les tâches mises en file dans `bosco_jobs` sous Rust ne sont pas vues par
  Nest, qui ne lit que `pgboss`.
- Une base créée à partir de zéro par l'image Rust n'a pas de journal
  Drizzle : Nest ne peut pas y tourner, donc cette installation ne peut pas
  revenir en arrière.
- Revenez au build Nest qui a migré la base en dernier, pas à un plus
  récent : Rust note les migrations plus récentes que le journal de Drizzle
  de son seul côté, et un Nest plus récent les rejouerait.

## Sauvegarde et restauration

`scripts/backup.sh` exporte la base et `scripts/restore.sh` la rejoue ; voir
le [guide de sauvegarde](backup.fr.md). Le fichier de clé maître n'est pas
dans l'export : sauvegardez-le à part.

## Dépannage

Si `--wait` signale « container ... is unhealthy », ou si
`docker compose ps` affiche `Restarting`, lisez `docker compose logs bosco`
(ou `bosco-local`) : l'application journalise pourquoi elle a refusé de
démarrer.

- Validation de l'environnement : l'application journalise une ligne
  d'erreur par problème, qui nomme la variable, par exemple `GOOGLE_CLIENT_ID is required`,
  `PUBLIC_URL must use https (plain http only on localhost)`,
  `GOOGLE_CLIENT_ID is set but GOOGLE_AUTH_ENABLED is not true: enable it or remove GOOGLE_CLIENT_ID`
  (variables Google restées dans `.env` en mode local) ou
  `BOSCO_MODULES names unknown modules: nope (registered: career, example-notes)`.
  Corrigez `.env` et relancez le même `up`.
- Fichier de clé maître absent : `up` échoue lui-même avec
  `bind source path does not exist: .../master-key`. Compose ne monte
  jamais un dossier vide à sa place.
- Clé maître illisible ou mal formée :
  `cannot read the master key file at /run/secrets/bosco-master-key` (le
  propriétaire n'est pas l'uid 1000, voir plus haut) ou
  `... is not valid base64`.
- Clé maître qui ne correspond pas :
  `The master key file does not match the database: it was rotated, or the file is stale ...`.
  La base enregistre l'empreinte de la clé quand la première clé de manager
  est créée. Remettez le bon fichier, depuis votre sauvegarde. N'en
  générez jamais un nouveau pour passer outre : les données chiffrées avec
  l'ancienne clé resteraient illisibles. Après une rotation, voir
  [Faire tourner la clé maître](crypto-envelope.fr.md#faire-tourner-la-clé-maître).
- Postgres pas sain : lancez `docker compose ps postgres` et
  `docker compose logs postgres`. Si le port de l'hôte est pris, changez
  `POSTGRES_PORT`. `password authentication failed for user "bosco"` dans
  les journaux de l'application signifie que `POSTGRES_PASSWORD` a changé
  après le premier démarrage : remettez la première valeur, ou changez le
  mot de passe du rôle dans Postgres pour qu'il corresponde.
- Port 3000 pris : changez `BOSCO_PUBLISH` (mode Google) ou `PORT` (mode
  local).
