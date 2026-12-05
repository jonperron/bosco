# Base de données

[English](database.en.md) · Français

bosco stocke tout dans PostgreSQL, sa seule dépendance externe. Le paquet
crate `bosco-db` (`crates/bosco-db`) possède les migrations SQL rejouables
(`crates/bosco-db/migrations`) et les requêtes ; le serveur Rust les applique
au démarrage. Le paquet `@bosco/db` (`packages/db`) n'est plus qu'une
bibliothèque de test et de développement : il insère les données de
démonstration avec le query builder Drizzle.

## Lancer Postgres en local

```bash
docker compose up -d postgres   # postgres:19, lié à 127.0.0.1 uniquement
cp .env.example .env            # définit DATABASE_URL
cargo run -p bosco-api          # migre la base au démarrage ; relançable
pnpm db:seed                    # données de démonstration fictives (example.com)
```

Il n'y a pas de commande de migration à part : démarrer le serveur migre la
base, et `pnpm db:seed` a besoin de ces tables, donc lancez-le après que le
serveur a migré.

Le port hôte est `${POSTGRES_PORT:-5432}` ; si 5432 est pris, changer
`POSTGRES_PORT` et `DATABASE_URL` ensemble dans `.env`.

Le seed est idempotent et refuse de tourner quand la base contient déjà une
organisation, des personnes ou des équipes qui ne sont pas des données de
démonstration (hors la personne du compte local), ou un compte autre que le
compte du mode local (sujet `local`).

Le manager de démonstration est la personne du compte local quand elle est
liée : le seed la lit, elle possède les deux équipes de démonstration et
manage directement les 12 personnes de démonstration, et la personne de démo
`Local manager` n'est pas insérée. En mode local, démarrez le serveur (il
migre et crée cette personne), puis lancez `pnpm db:seed` : le manager local
voit la démo. Sinon le seed insère une personne `Local manager`, e-mail
`manager@localhost`, qui ne dépend de personne, avec le même rôle. En mode
Google rien ne change : lancez le seed avant toute connexion. Limite connue :
les lignes de module (tâches, parcours) d'un manager local qui a utilisé
l'app sans personnes ne sont pas vérifiées. Lancer le seed une seule fois,
avant usage : le relancer remet les lignes de démo supprimées depuis.

## Tests

- `pnpm test` n'a besoin d'aucune base ;
- `cargo test -p bosco-db` lance les tests des migrations et du schéma sur un
  vrai Postgres. Il faut `DATABASE_URL` et un rôle autorisé à
  `CREATE DATABASE` : il crée une base jetable et la supprime à la fin ;
- `pnpm test:integration` lance la suite boîte noire (`apps/api`) contre le
  binaire Rust, sur une base jetable.

## Nouvelles migrations

Ajouter un fichier SQL écrit à la main dans `crates/bosco-db/migrations`
(numéro suivant, par exemple `0015_nom.sql`), appliqué dans l'ordre par sqlx.
Les contraintes qui interdisent le chevauchement des périodes sont des
contraintes `EXCLUDE`, dans `0001_period_overlap.sql`. Mettre à jour à la
main le schéma Drizzle de `packages/db/src/schema.ts`, car le seed et les
fixtures de test s'en servent.

L'API applique les migrations en attente au démarrage, avant d'écouter. Elle
prend un verrou consultatif Postgres : plusieurs instances de l'API qui
démarrent en même temps migrent sans risque, chacune à son tour. Il n'y a
pas encore de limite d'attente.

## Le modèle de données `core`

- `organisation` : exactement une ligne — une organisation par installation ;
- `person` : un nom affiché et un e-mail, unique sans tenir compte de la
  casse. Une personne est une fiche ; seule la personne d'un manager est liée à un
  compte de connexion (`account.person_id`, voir plus bas) ;
- `team`, avec un propriétaire facultatif, `manager_person_id` (le jeu de
  démo y met le manager local) ;
- `team_membership` et `manager_attachment` : historique avec un début et
  une fin facultative (`[started_at, ended_at)`, ouverte tant que la fin est
  vide). Les périodes ne se chevauchent jamais : à tout instant, une
  personne est au plus une fois dans une équipe donnée et a au plus un
  manager ; personne n'est son propre manager, et un déclencheur refuse tout cycle de
  managers, à toute profondeur (A manage B, B manage C, C manage A) ;
  une passation termine les appartenances ouvertes de la personne dans les
  équipes dont l'ancien manager est propriétaire, à l'instant du changement
  de rattachement et dans la même transaction ; les appartenances aux autres
  équipes ne changent pas, et les lignes terminées restent comme historique ;
- `account` : le compte de connexion d'un manager (voir plus bas) ;
- `session` : une session ouverte d'un compte ;
- `manager_key` : une clé de chiffrement courante par personne manager
  (`manager_person_id` est la clé primaire, vers `person`) : la clé de
  données enveloppée, au format v3 de `@bosco/crypto`. La clé de données en
  clair n'est jamais stockée (voir `crypto-envelope.fr.md`) ;
- `master_key_state` : une ligne unique (migration `0006`) qui désigne la clé
  maître sous laquelle les clés des managers stockées sont enveloppées :
  `fingerprint` (un BLAKE2b à clé d'une étiquette fixe, sous la clé maître,
  jamais la clé elle-même) et un drapeau `rotating`, levé pendant une
  rotation de la clé maître, en cours ou interrompue.
  `POST /api/manager-key` répond 503 `master_key_busy` tant que le drapeau
  est levé, et 503 `master_key_mismatch` quand la clé maître de l'API ne
  correspond pas à l'empreinte (voir `crypto-envelope.fr.md`) ;
- `audit_log` : journal en ajout seul des accès aux données privées
  (migration `0008`), une ligne par action : `decrypt` (un module lit une
  donnée privée, 0008), `export` (le fichier d'export d'une personne est
  rendu, 0009), `erase` (une personne est effacée, 0010), `reencrypt` (un
  champ d'une note 1:1 d'un manager effacé est rescellé pour le nouveau
  propriétaire, 0011) et `discard` (un champ qui ne s'ouvre plus est
  abandonné pendant cette reprise, 0011). Chaque ligne porte l'acteur
  (identifiant de la personne manager ; nul pour une action du système comme
  la purge de conservation), l'action, le nom du module, la finalité et l'heure. Il n'a
  aucune clé étrangère vers `person`, donc les lignes survivent à un
  effacement. `appendAuditEntry` de `@bosco/db` l'écrit ; aucune route HTTP
  ne le lit encore ;
- les clés étrangères restreignent les suppressions : une personne ou une
  équipe encore référencée ne peut pas être supprimée. Les sessions font
  exception : elles sont supprimées avec leur compte.

bosco s'adresse aux seuls managers, pour leur propre usage : un manager crée
des fiches pour des personnes qui ne se connectent jamais, et aucun compte
collaborateur n'est prévu (un module peut leur servir un formulaire
public à jeton, ce qui n'est pas un compte). Les personnes sont saisies à la main ou importées
en CSV ; les écrans et les routes de l'une et l'autre arrivent dans des lots
ultérieurs, avec l'authentification.

## Comptes et sessions

En mode local (par défaut), l'API crée un compte manager implicite au
démarrage. En mode Google, tout compte Google vérifié du domaine de
l'entreprise se connecte comme manager, et son compte est créé à la
première connexion : ni administrateur, ni invitation, ni rôle. Un compte contient le sujet OIDC
(l'identité stable, unique), un e-mail (unique sans tenir compte de la
casse) et un nom affiché. À la
connexion (mode Google et local), le compte est lié à la personne de même
e-mail, sans tenir compte de la casse, créée si elle manque
(`account.person_id`). Une personne qui a déjà un manager actuel (un
rattachement ouvert) n'est jamais réclamée par un compte : le compte reste
alors non lié, sans personne ni accès, et le lien est retenté à la
connexion suivante. Note de mise à jour : une personne suivie par un
manager n'est jamais liée à la connexion, même si son e-mail correspond.

Les sessions vivent en base, donc se déconnecter les révoque. Une session
ne stocke que l'empreinte SHA-256 d'un jeton aléatoire de 256 bits ; la base
refuse tout ce qui n'est pas une empreinte SHA-256 hexadécimale, si bien
qu'un jeton brut ne peut pas être stocké par erreur. Son expiration est
calculée sur l'horloge de la base.

`@bosco/db` exporte les fonctions ; les routes de connexion de l'API les
utilisent (voir le [guide d'authentification](authentication.fr.md)) :

- `upsertAccountFromOidc(db, { subject, email, displayName })` : l'appelant
  doit avoir vérifié l'ID token. Reconnaît le compte par son sujet, suit les
  changements d'e-mail et de nom. Un e-mail détenu par un autre sujet lève
  `AccountEmailConflictError` (sans cause : l'erreur du pilote cite
  l'e-mail) : les comptes ne sont jamais fusionnés ;
- `createSession(db, accountId, lifetimeSeconds)` renvoie le jeton brut,
  lisible cette seule fois, et son expiration. Une durée qui n'est pas un
  nombre entier de secondes de 1 à 2^31 - 1 lève une `RangeError` ;
- `findSession(db, token)` renvoie le compte et l'expiration, ou `null` si
  le jeton est inconnu ou expiré ;
- `deleteSession(db, token)` déconnecte, et indique si une session
  correspondait ;
- `deleteAccountSessions(db, accountId)` déconnecte partout : elle supprime
  toutes les sessions du compte et renvoie leur nombre ;
- `deleteExpiredSessions(db)` supprime les sessions expirées et renvoie
  leur nombre.

## Importer des personnes en CSV

`importPeopleCsv(db, csvText)`, dans `@bosco/db`, importe des personnes
depuis un fichier CSV. La route HTTP ci-dessous utilise un autre format, plus étroit.

```csv
display_name,email,manager_email
Ada Alpha,ada@example.com,
Bo Beta,bo@example.com,ada@example.com
```

- CSV RFC 4180 : séparateur virgule, champs entre guillemets doubles
  facultatifs, un guillemet doublé pour un guillemet, fins de ligne CRLF, LF
  ou CR. Les lignes vides sont ignorées.
- La ligne d'en-tête est obligatoire. Les colonnes `display_name` et `email`
  sont obligatoires, `manager_email` est facultative ; l'ordre et la casse
  des colonnes sont libres. Toute autre colonne, ou une colonne répétée,
  fait rejeter le fichier. Chaque ligne a autant de champs que l'en-tête ;
  les espaces autour d'une valeur sont ignorés.
- Les e-mails sont en ASCII imprimable, avec un seul `@` et un point dans le
  domaine ; rien ne vérifie qu'ils sont distribuables.
  Les noms affichés ne peuvent pas contenir de caractères de contrôle
  (tabulation, NUL...). Un e-mail répété dans le fichier, ou une personne
  désignée comme son propre manager, est une erreur.
- Tout ou rien : une seule ligne invalide fait rejeter tout le fichier, et
  rien n'est écrit. L'erreur liste chaque problème par ligne et par colonne,
  jamais une valeur du fichier ; le message montre les 20 premiers.
- Les personnes sont reconnues par leur e-mail, sans tenir compte de la
  casse : un e-mail connu met à jour le nom affiché, un nouveau crée une
  personne. L'import renvoie le nombre de personnes créées, renommées et
  ayant changé de manager.
- Un `manager_email` non vide doit désigner quelqu'un du fichier ou déjà en
  base. S'il désigne un nouveau manager, le rattachement ouvert se termine
  et un nouveau commence au même instant ; l'historique est conservé. Un
  `manager_email` vide laisse le manager actuel tel quel.
- Un fichier qui ferme un cycle de managers, seul ou avec des managers déjà
  en base, est refusé (`ManagerCycleError`) ; rien n'est écrit.
- Les imports passent un par un (un verrou consultatif Postgres). Les
  autres écritures qui créent ou rattachent une personne (ajout d'une
  personne gérée, passation, rattachement à la première connexion)
  prennent le même verrou et attendent donc la fin d'un import. L'attente est bornée : au bout de 5
  secondes, l'écriture abandonne avec `PeopleWritesBusyError` (l'API répond
  alors HTTP 503 avec `Retry-After: 5`) au lieu de rester bloquée derrière un
  long import.

Pas encore pris en charge : les équipes, le retrait d'un manager, les
fichiers séparés par `;`, les e-mails hors ASCII, une taille maximale (la
bibliothèque n'en a pas ; la route HTTP en a une). Un fichier compte au plus 20 000 lignes environ (la
limite de paramètres d'une requête Postgres). La reconnaissance des e-mails
suppose une locale de base où `lower()` transforme `I` en `i` : une locale
turque ne le fait pas.

## Importer des personnes en HTTP

`POST /api/people/import` importe des personnes pour le manager connecté.
Le corps est le fichier CSV, envoyé en `text/csv` (tout autre type répond
415 `unsupported_media_type`). Son format diffère de celui de la
bibliothèque :

```csv
display_name,email
Ada Alpha,ada@example.com
Bo Beta,bo@example.com
```

- L'en-tête est exactement `display_name` et `email`, dans l'ordre voulu. Il
  n'y a pas de colonne manager : un fichier ne déplace jamais personne vers
  un autre manager, cela passe par la route de passation.
- Les noms et les e-mails suivent les mêmes règles que les routes manuelles
  des personnes.
- L'import est limité à celui qui l'envoie. Un nouvel e-mail crée une
  personne que l'importeur gère ; l'e-mail d'une personne qu'il gère la
  renomme. Tout autre e-mail déjà connu fait refuser tout le fichier avec
  `not_managed` à la première ligne concernée, sans dire qui gère cette
  personne. La réponse est 200 avec le nombre de personnes `created` et
  `updated`.
- Tout ou rien : une seule ligne invalide fait rejeter le fichier, et rien
  n'est écrit.
- Limites : 1 Mio (413 `payload_too_large`) et 5 000 lignes. Après 5
  secondes d'attente du verrou des personnes, ou 5 secondes pour une
  requête, l'API répond 503 avec `Retry-After: 5` et le code
  `people_writes_busy` ou `people_import_timeout`.
- Un fichier refusé répond 422 avec `code: "people_csv_invalid"` et
  `problems`, une liste de `{ line, code }` (jamais une valeur du fichier ;
  100 au plus). Les codes sont `csv_syntax`, `empty_file`, `invalid_header`,
  `too_many_rows`, `field_count`, `display_name_invalid`, `email_invalid`,
  `email_duplicate` et `not_managed`.
