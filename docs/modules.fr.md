# Modules

Un module ajoute une fonctionnalité de management à bosco sans toucher au
socle. C'est du code maison, relu, compilé dans l'image Docker.

## Modèle de menace (décidé le 2026-11-30)

Les modules sont de confiance. Un module tourne dans le même processus Node
que l'API : il peut tout ce que l'API peut. Le rôle Postgres propre à chaque
module (son schéma, aucun droit sur `core`) protège contre les erreurs d'un
module, comme une requête sur la mauvaise table. Il ne protège pas contre un
module hostile. N'activez que des modules que vous avez relus. Dans le processus de l'API, un module peut encore
atteindre la base du socle, `ModuleJobs` et tout provider par `ModuleRef` :
seul le test d'imports statiques l'en empêche, et ce risque est accepté.

Sur un cluster Postgres partagé avec d'autres applications, exécutez aussi
`REVOKE CONNECT ON DATABASE <base de bosco> FROM PUBLIC;`, pour que les
rôles extérieurs à bosco ne puissent pas se connecter à sa base.

## Activer des modules

Renseignez `BOSCO_MODULES` avec une liste de noms séparés par des virgules
(par exemple `BOSCO_MODULES=career`). Vide ou absent : aucun module.
Un nom inconnu arrête l'API au démarrage. L'image embarque deux modules :
`example-notes` (l'exemple détaillé plus bas) et `career`, dont les
fonctions arrivent tranche par tranche (spécification :
`openwiki/modules/career.md` ; parcours partagés : `docs/career-paths.fr.md` ; plan de formation : `docs/training-plan.fr.md` ; constructeur de plan : `docs/plan-builder.fr.md`). Activer `career` lui donne le
schéma `module_career`
et son rôle. Un module désactivé n'est pas
monté : ses routes répondent 404, son schéma et ses lignes restent. S'il a
été installé une fois (son rôle et son schéma existent), l'API rafraîchit
quand même son rôle et applique ses migrations en attente au démarrage, sans
routes ni workers, pour que son hook d'effacement ne rencontre jamais un
ancien schéma. Une migration en échec d'un tel module arrête le démarrage.

## Droits au déploiement

Au démarrage, l'API crée pour chaque module activé un rôle Postgres et un
schéma `module_<nom>`. Donc :

- l'utilisateur de `DATABASE_URL` a besoin de `CREATEROLE` et de `CREATE` sur
  la base (l'utilisateur Postgres du compose a déjà les deux) ;
- `DATABASE_URL` doit contenir le mot de passe de cet utilisateur quand des
  modules sont activés : les mots de passe des rôles de module en dérivent,
  et l'API refuse de démarrer sans lui.

Le socle fait aussi tourner sa propre file de tâches, dans le schéma
`bosco_jobs` (tables `job` et `schedule`). C'est une migration du socle,
appliquée avec les autres au démarrage. Les modules n'ont aucun accès à la
file, et les rôles de module ne peuvent pas lire le schéma `bosco_jobs`.

## Écrire un module

1. Manifeste. Exportez un `ModuleManifest` de `@bosco/module-sdk` : `name`
   (mots en minuscules reliés par des tirets, 40 caractères au plus),
   `version`, `rights` (`people:read`, `crypto`), `controllers`, `providers`
   optionnels, et le chemin absolu du dossier `migrationsFolder` de Drizzle.
   Les routes sont montées sous `/api/modules/<nom>/`, pour les managers
   connectés uniquement. Un module ne dépend d'aucun paquet `@bosco/*`
   hormis `@bosco/module-sdk` ; un test le vérifie.
2. Contrat. Les services injectent `CORE_CONTRACT` (les personnes du manager
   courant, identifiant et nom affiché seulement, plus, avec `people.find`,
   `managedSince`, le début du rattachement actuel du manager ; `managerId()` ; `encrypt`
   et `decrypt` avec la clé du manager ; `teams.list()`, les équipes du manager, identifiant et nom, droit `people:read` ; `teams.ofPerson(personId)`, les équipes du manager dont la personne est membre actuel, vide si la personne n'est pas managée actuellement, `people:read` ; `currency()`, la `BOSCO_CURRENCY` de l'installation, sans droit ; `oneOnOne`, plus bas) et `MODULE_DATABASE` (un client Drizzle sous le
   rôle propre du module). Un appel dont le droit manque au manifeste lève
   une erreur. Un module ne lit jamais les tables du socle.
3. Tables. Déclarez-les avec un simple `pgTable('item', ...)`, jamais avec
   `pgSchema` : le framework crée le schéma `module_<nom>` et y fixe le
   `search_path` du rôle, donc la même table et la même migration atterrissent
   dans le bon schéma.
4. Erreurs de chiffrement. `encrypt` et `decrypt` peuvent rejeter avec
   `EncryptionNotConfiguredError` (l'installation n'a pas de clé maîtresse),
   `NoManagerKeyError` (le manager n'a pas encore créé sa clé), `decrypt`
   aussi avec `NotDecryptableError` (le chiffré ne s'ouvre pas avec la clé de
   ce manager, par exemple une note écrite par un manager précédent), ou
   `PurposeTooLongError` quand votre `purpose` dépasse `MAX_PURPOSE_LENGTH`
   (200 caractères, tous deux exportés par `@bosco/module-sdk`). L'usage
   désigne un enregistrement et sert à être conservé dans le journal
   d'audit : il reste court, `note:<uuid>` convient. Attrapez les trois
   premières et répondez au manager par un message clair ; la dernière est
   un bogue du module.
5. Événements. Le champ `events` du manifeste associe un nom d'événement du
   socle à une classe de gestionnaire, et exige le droit `events:subscribe`.
   La v0 n'a qu'un événement, `person.handed-over` (`personId`,
   `previousManagerId`, `newManagerId`, identifiants seulement). Il est mis
   en file dans la transaction de transfert : un transfert annulé n'en met
   aucun. Le gestionnaire reçoit le contrat du manager précédent, qui ne
   retrouve plus la personne.
6. Tâches. Le champ `jobs` du manifeste associe un nom de tâche (mots en
   minuscules reliés par des tirets) à une classe de gestionnaire, et exige
   le droit `jobs`. Un module en met une en file avec
   `core.jobs.enqueue(name, data?)` : `data` est un objet JSON de 64 Kio au
   plus. Il est stocké en clair dans `bosco_jobs.job` : n'y mettez que des
   identifiants ou du chiffré, jamais de clair privé. Le gestionnaire
   s'exécute avec le contrat du manager qui a mis la tâche en file ; les
   données écrites par le module ne choisissent jamais le manager.
7. Gestionnaires. Les classes de gestionnaire d'événement et de tâche
   deviennent des providers du module : elles injectent `MODULE_DATABASE`,
   jamais `CORE_CONTRACT`. Elles sont appelées avec `(input, core)`, où
   `core` est un `CoreContract` lié à un seul manager. Le manifeste est
   vérifié au démarrage : un événement inconnu, un nom de tâche invalide ou
   un droit manquant arrête l'API.
8. Audit. Chaque `decrypt` écrit une ligne dans le journal d'audit du socle
   (manager, nom du module, finalité) avant de rendre le clair. La finalité
   est stockée telle quelle et conservée après l'effacement de la personne :
   elle ne doit jamais contenir de donnée personnelle. Nommez
   l'enregistrement par son identifiant, comme `note:<id>`, jamais par un
   nom ou un contenu. Si
   l'écriture échoue, `decrypt` lève une `ServiceUnavailableException` 503
   et ne rend rien ; laissez-la remonter ou invitez le manager à réessayer.
   Aucune route ne lit encore ce journal.
9. Export RGPD. Le champ optionnel `gdpr` du manifeste désigne une classe
   qui implémente `GdprHooks`, avec `export(personId, core)`. C'est un
   provider du module (injectez `MODULE_DATABASE`, jamais `CORE_CONTRACT`) ;
   il s'exécute hors requête, quand le manager de la personne l'exporte
   (`GET /api/people/:id/export`), et `core` est un `CoreContract` lié à ce
   manager. Ce qu'il rend va sous `modules.<nom>` dans le fichier ; seuls les
   modules activés sont sollicités. Déchiffrez par `core.decrypt` et omettez
   entièrement, sans chiffré, compte ni métadonnée, ce qu'il refuse avec
   `NotDecryptableError` (le chiffré ne s'ouvre pas avec la clé de ce
   manager), `NoManagerKeyError` ou `EncryptionNotConfiguredError`. Les
   autres erreurs, défaillances de clé comprises, remontent et font échouer
   l'export.
10. Effacement RGPD. Un module qui détient des données sur des personnes doit
    déclarer le champ optionnel `gdprErase` du manifeste, de type
    `GdprErase = (personId: string, db: ModuleDatabase) => Promise<void>`.
    C'est une fonction simple, pas un provider, car un module désactivé n'a
    pas de conteneur Nest. Elle s'exécute quand `DELETE /api/people/:id`
    efface une personne, pour tous les modules compilés dans l'image,
    activés ou non (ignorée si le rôle ou le schéma du module n'a jamais été
    créé). Elle reçoit un client connecté avec le rôle propre du module, pas
    de contrat, et ne déchiffre rien. Supprimez ce qui concerne la personne
    et ce qu'elle a écrit comme manager. Elle doit être idempotente : une
    reprise la relance. Elle s'exécute avant que le socle supprime quoi que
    ce soit, requêtes et attentes de verrou bornées à 5 s ; une erreur ou un
    dépassement arrête l'effacement (503 `erasure_incomplete`), le socle reste
    intact et les modules déjà passés restent effacés. Gardez les données
    personnelles hors du message d'erreur. Qui manage encore quelqu'un ne
    peut pas être effacé (409 `still_manages`). Ne supprimez pas les notes 1:1
    qu'un manager effacé a écrites sur d'autres personnes : voir le point
    suivant.
11. Reprise des notes RGPD. Un module qui stocke des notes 1:1 doit déclarer
    le champ optionnel `gdprNoteHandover: GdprNoteHandover` du manifeste, avec
    `subjects(authorManagerId, db)` (les personnes distinctes sur lesquelles
    portent les notes du manager) et `reencrypt(authorManagerId, db, reseal)`
    (rescellez chaque champ de chaque note via `reseal`, et enregistrez
    chaque note d'un coup : nouveaux chiffrés, nouveau propriétaire comme
    auteur, toujours archivée ; idempotent).
    `reseal` renvoie null pour un champ qui ne s'ouvre plus (altéré, ou
    scellé sous un autre objectif) : le socle l'a abandonné, donc le module
    doit vider ce champ, ou supprimer l'enregistrement qui le contient. Ce sont de simples fonctions,
    exécutées avec le rôle du module, pour les modules activés ou non, avant
    tout hook d'effacement. Quand un manager est effacé, le socle rechiffre
    ses notes pour le manager actuel de chaque personne concernée, sous le
    même objectif lié au module, et écrit une ligne d'audit `reencrypt` par
    champ, ou une ligne `discard` sans contenu pour un champ abandonné. Toute
    autre panne de chiffrement (clé maître ou clé de manager cassée, ou champ d'une version de format que
    cette version ne lit pas) fait
    échouer l'effacement par un 503 et n'abandonne rien. Le nouveau
    propriétaire devient l'auteur et lit les notes quelle que soit la valeur
    de `ONE_ON_ONE_SHARING`. Il refuse par 409 `notes_subject_unmanaged` (une personne n'a pas
    de manager actuel), 409 `notes_owner_no_key` (ce manager n'a pas encore de
    clé : il la crée, puis l'effacement est relancé) ou 501 (chiffrement non configuré), avant toute suppression. Un
    échec après le déplacement de certaines notes les laisse déplacées ; une
    nouvelle tentative termine. Voir `GdprNoteHandover` dans
    `packages/module-sdk/src/index.ts`.
12. Rétention (facultative). Un module à données bornées dans le temps peut
    déclarer le champ `purge` du manifeste, de type `ModulePurge = (olderThan:
Date, db: ModuleDatabase) => Promise<number>` : supprimer les lignes du
    module plus anciennes que `olderThan` et répondre combien sont parties.
    La purge quotidienne l'exécute avec le rôle propre du module, seulement
    pour un module que l'installation nomme dans
    `MODULE_RETENTION_DAYS=<module>:<jours>` ; nommer un module sans hook
    arrête l'API au démarrage. Il doit être idempotent et garder les données
    personnelles hors du message d'erreur (un échec est noté `failed=<code>`
    dans le journal d'audit). `example-notes` et `career` n'en déclarent
    aucun.

## Paquet, enregistrement et tests

- Paquet : un paquet de workspace sous `modules/<nom>`, nommé
  `@bosco/module-<nom>` (copiez `modules/example-notes/package.json` : ESM,
  `exports` vers `dist`, `files: ["dist/", "migrations/"]`, construit avec
  `tsc`). Il dépend de `@bosco/module-sdk` et des bibliothèques qu'il
  utilise (`@nestjs/common`, `drizzle-orm`, ...), d'aucun autre `@bosco/*`
  (`apps/api/test/modules/module-boundary.test.ts` le vérifie).
- Enregistrement : ajoutez le paquet aux dépendances de
  `apps/api/package.json` et son manifeste à `REGISTERED_MODULES` dans
  `apps/api/src/modules/registry.ts`. Le registre est statique : aucun code
  de module n'est chargé hors du build, donc un nouveau module part dans une
  nouvelle image, et `BOSCO_MODULES` l'active ensuite.
- Migrations : des fichiers SQL dans `migrations/` avec un journal Drizzle
  `migrations/meta/_journal.json`, une entrée par fichier (`idx`, `version`
  `"7"`, `when`, `tag` = le nom du fichier sans `.sql`, `breakpoints`
  `true`) ; voir `modules/career/migrations`. Écrivez du SQL simple sans
  préfixe de schéma : le `search_path` est le schéma du module. Elles
  s'exécutent au démarrage avec le rôle du module.
- Écrans web et i18n : les écrans vivent dans l'application web (exemple :
  `apps/web/src/notes/`). Ils appellent les routes du module par le client
  typé généré (les routes sont dans le contrat OpenAPI, donc
  `pnpm openapi:check` les couvre), n'affichent l'écran que si
  `GET /api/modules` liste le module, et tirent chaque texte de
  `apps/web/src/i18n/locales/fr.json` et `en.json` (`pnpm i18n:check`).
- Tests : des tests d'intégration dans `apps/api/test/modules/` contre le
  Postgres du compose (exemples : `example-notes.integration.test.ts`,
  `career-module.integration.test.ts`), lancés par
  `pnpm test:integration`. Une base simulée ne compte pas.
- Hooks RGPD : `modules/example-notes/src/notes.gdpr.ts` implémente `gdpr`
  (export) et `gdprErase` (effacement), branchés dans
  `modules/example-notes/src/index.ts`.

## Notes de 1:1 : `oneOnOne`

Mail (contrat Rust). Droit `people:email` : `find_person_email(person)`
renvoie l'e-mail d'une personne que le manager gère actuellement, `None`
sinon. Droit `mail` : `send_mail(person, subject, text_body)` renvoie
`Ok(true)` si envoyé, `Ok(false)` si la personne n'est pas managée
actuellement (rien n'est envoyé). Texte brut ; l'adresse vient du socle,
jamais du module ; l'objet tient sur une ligne non vide de 200 caractères
au plus, le corps de 64 Kio au plus. Chaque tentative écrit une entrée
d'audit `mail` (manager, personne, module ; sans le corps) avant l'envoi,
et rien n'est envoyé si cette écriture échoue. Un manager est limité à 100
tentatives par heure (fenêtre glissante, tous modules confondus, y compris
les tentatives refusées par le serveur SMTP ; non configurable) : au-delà,
l'appel renvoie `MailRateLimited` (HTTP 429, code `mail_rate_limited`,
`Retry-After` en secondes), sans entrée d'audit ni envoi. Un job dont le
gestionnaire le renvoie échoue définitivement et l'e-mail est abandonné :
remettez-le en file plus tard si besoin. Appelez-le depuis un job du
module et marquez l'e-mail envoyé dans la transaction du job, car les jobs
sont rejoués. Il exige `SMTP_URL` et `SMTP_FROM` (voir [le guide
d'installation](install.fr.md)).

Pour une note sur une personne, utilisez `core.oneOnOne` plutôt que
`encrypt` et `decrypt` simples ; ceux-ci refusent une finalité qui commence
par `one-on-one:`.

- `oneOnOne.encrypt({personId, plaintext, purpose})` rend `null` si le
  manager ne gère pas la personne. Le socle lie l'identifiant de la personne
  au chiffré.
- `oneOnOne.decrypt({personId, authorManagerId, ciphertext, purpose})` rend
  `null` sauf si le socle autorise la lecture : l'auteur toujours ; avec
  `ONE_ON_ONE_SHARING` activé, aussi le manager actuel de la personne, pour
  les notes des managers précédents. Le socle choisit la clé de l'auteur.
  L'appel est audité comme `decrypt` : acteur, personne, et finalité
  `one-on-one:author:<idAuteur>:<finalité>`. Il rejette avec
  `NotDecryptableError` quand la note ne s'ouvre pas (déplacée vers un autre
  enregistrement, champ ou personne, ou altérée).
- `oneOnOne.canRead({personId, authorManagerId})` dit si `decrypt` serait
  autorisé, selon la même règle, sans rien lire ni auditer. Servez-vous-en
  pour filtrer une liste avant de déchiffrer.
- Le plafond de 200 caractères de la finalité compte le préfixe
  `one-on-one:<personId>:` : une finalité de 1:1 fait donc 152 caractères au
  plus.

## Exemple complet : `example-notes`

`modules/example-notes` est un petit module à copier. Activez-le avec
`BOSCO_MODULES=example-notes`.

- Manifeste (`src/index.ts`) : droits `people:read`, `crypto`,
  `events:subscribe` ; un contrôleur, un service, un gestionnaire
  d'événement.
- Hooks RGPD : `gdpr.export` rend les notes sur la personne que le manager
  qui exporte peut ouvrir par `core.oneOnOne.decrypt` (les siennes et, avec
  `ONE_ON_ONE_SHARING` activé, les notes archivées des managers précédents ;
  les notes indéchiffrables sont omises). `gdprErase` supprime les notes sur
  la personne. `gdprNoteHandover` confie les notes qu'elle a écrites comme
  manager au manager actuel de la personne concernée, rechiffrées et toujours
  archivées, au lieu de les supprimer.
- Table (`src/note.table.ts`) : un simple `pgTable` avec l'identifiant de la
  personne, celui du manager auteur, le chiffré et un `archivedAt`.
- Service (`src/notes.service.ts`) : chiffre et déchiffre via
  `core.oneOnOne`, et traduit `NoManagerKeyError` en 409 et
  `EncryptionNotConfiguredError` en 501.
- Gestionnaire d'événement (`src/handed-over.handler.ts`) : sur
  `person.handed-over`, il archive les notes du manager précédent sur cette
  personne. C'est un confort : l'état archivé n'en dépend pas (voir
  ci-dessous).
- Routes : `GET` et `POST /api/modules/example-notes/people/{personId}/notes`.
  Une note archivée est en lecture seule : aucune route de modification.

Comportement :

- L'auteur liste toujours ses propres notes sur une personne, même après le
  transfert (affichées archivées). Le manager actuel reçoit aussi les notes
  des managers précédents que le socle l'autorise à lire ; un ancien auteur
  dont la clé a disparu est ignoré.
- Une note est active seulement si son auteur est le manager actuel de la
  personne et qu'elle a été créée à ou après `managedSince` ; sinon elle
  est archivée et en lecture seule. Le service le déduit à chaque lecture
  du rattachement actuel du manager, que `person.handed-over` ait tourné
  ou non.
- Module désactivé : ses routes répondent 404 et ses données restent. Un
  transfert ne met alors aucun événement en file pour lui, une fenêtre de
  transfert peut passer avant l'exécution de l'événement, et un retour
  A puis B puis A rend la personne à A : dans les trois cas, les notes
  plus anciennes se lisent quand même comme archivées.
- L'application web appelle `GET /api/modules` (session de manager), qui
  répond `{enabled: string[]}`, et n'affiche le panneau de notes de 1:1
  (français et anglais) sur chaque personne gérée que si `example-notes`
  tourne.

## Routes publiques (modules Rust)

Les personnes n'ont pas de compte, mais un module peut leur servir un
formulaire public à jeton (un lien de sondage, par exemple). Le manifeste
déclare le droit `public` (`ModuleRight::Public`) ; `Module::public_routes(db)`
renvoie alors un routeur monté sous `/api/public/modules/<nom>/`, sans
session. Un module sans ce droit n'y monte rien. Le cœur ajoute :

- le contrôle d'origine de l'application : en mode Google, une écriture exige
  `Origin` égal à `PUBLIC_URL` ; en mode local, la règle de la boucle locale
  s'applique ;
- une limite de 60 POST par minute et par IP cliente (IPv6 par /64). La clé
  est le pair TCP ou, quand le pair est dans `TRUSTED_PROXIES` (IP ou CIDR
  séparés par des virgules, voir [Installation](install.fr.md#connexion-google-mode-google)),
  le dernier saut de `X-Forwarded-For` (un saut mal formé retombe sur le
  pair ; d'un autre pair, l'en-tête est ignoré). Non défini : aucun pair
  n'est cru, boucle locale comprise, donc tous les clients derrière un proxy
  partagent une fenêtre ; une valeur invalide arrête le démarrage ;
- un plafond de corps de 100 Kio et `Cache-Control: no-store` ;
- `Cookie` et `Authorization` retirés des requêtes, `Set-Cookie` des
  réponses ;
- pas de `CoreContract` : un handler public n'atteint que les tables de son
  module ;
- sous `/api/public/modules/<nom>/`, le chemin appartient au module et est
  gardé tel qu'envoyé (le préfixe ignore la casse).

Aide aux jetons dans `bosco-contract` : `PublicToken::generate()` (32 octets
du générateur du système, base64url, 43 caractères) et
`PublicTokenHash::of_link` (SHA-256). Stockez l'empreinte et cherchez le jeton
par empreinte. Un jeton ne figure jamais dans un chemin ni dans une chaîne de
requête (journaux de proxy) : le formulaire le POSTe dans le corps JSON, pour
lire le formulaire comme pour répondre. Un jeton inconnu, mal formé, expiré ou
utilisé, et un corps sans jeton, reçoivent le même 404 (`HttpError::NotFound`).
Les lectures étant des POST, elles exigent l'origine de l'application (mode
Google) et comptent dans la limite par IP. Consommez un jeton à usage unique par un seul
`UPDATE` conditionnel, dans la transaction de la réponse ; un formulaire
anonyme ne garde aucun lien entre la réponse et la ligne du jeton.

Un lien public est `PUBLIC_URL/s#<jeton>` : le jeton est dans le fragment,
jamais envoyé à un serveur. Côté web, `/s` affiche une page publique hors de la coque de
l'application (aucun appel de session, français et anglais). Le formulaire
d'un module se branche sur `PublicShell` et lit son jeton avec
`publicTokenFromHash(location.hash)`.

## Reprises et arrêt

Un gestionnaire en échec est relancé 3 fois (4 tentatives en tout), avec un
délai exponentiel (5 s de base, doublé à chaque fois, plafonné à 300 s).
Chaque échec est enregistré et journalisé sous la forme d'un nom et d'un
message d'erreur : le texte de l'erreur de votre gestionnaire n'est pas
conservé, seul le message générique « The module's handler failed. » l'est
(une erreur de base de données ne garde que son code SQLSTATE) ;
diagnostiquez donc par les journaux propres à votre module, s'il en a ;
l'échec final est journalisé comme erreur. Une tâche dont le manager n'est
plus manager (effacé) échoue aussitôt, sans nouvelle tentative.

Un exécuteur par instance interroge la file toutes les 2 s et lance une
tâche à la fois ; plusieurs instances partagent la file sans exécuter une
tâche deux fois au même moment (`FOR UPDATE SKIP LOCKED`). Une tâche est
tenue sous un bail de 15 minutes : si l'instance plante ou que le
gestionnaire dépasse, le bail expire et la tâche retourne dans la file. La
livraison est donc au moins une fois : un gestionnaire doit tolérer une
seconde exécution. Un événement est mis en file dans la transaction qui le
provoque : il n'existe que si elle est validée.

À l'arrêt, l'exécuteur ne prend plus rien et attend jusqu'à 10 s la tâche en
cours, avant la fermeture du pool de base du socle.

La tâche quotidienne du socle, la purge de rétention, s'exécute à 03:00 UTC.
Une seule ligne de planification la pilote, quel que soit le nombre
d'instances ; une exécution manquée pendant que toutes les instances étaient
arrêtées a lieu au démarrage suivant. Les tâches terminées ou en échec sont
purgées après `JOB_RETENTION_DAYS`.

Un module désactivé n'a aucun worker et ne reçoit aucun nouvel événement. Ses
tâches en file restent (les tâches en attente ne sont jamais purgées) et
s'exécutent quand le module est réactivé.

## Limites connues

- Les lignes de `bosco_jobs.job` portent l'identifiant du manager et les
  données du module. L'effacement RGPD d'une personne ou d'un manager
  supprime les tâches mises en file pour lui ou dont les données citent son
  identifiant. L'export n'inclut pas ces lignes : il ne couvre que ce que
  rend `gdpr.export`.
- Un hook `gdpr.export` n'a pas encore de délai maximal.
- Une écriture de note concurrente d'un effacement peut laisser une note
  orpheline : les écritures des modules ne prennent pas le verrou des
  personnes. Plus généralement, une écriture du manager qui efface, pendant
  l'effacement, peut y survivre (limite acceptée).
- Le texte libre qui nomme une personne (dans les notes d'une autre
  personne, par exemple) n'est pas effacé (limite acceptée).
