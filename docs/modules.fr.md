# Modules

Un module ajoute une fonctionnalité de management à bosco sans toucher au
socle. C'est du code maison, relu, compilé dans l'image Docker.

## Modèle de menace (décidé le 2026-11-30)

Les modules sont de confiance. Un module tourne dans le même processus que
l'API : il peut tout ce que l'API peut. Le rôle Postgres propre à chaque
module (son schéma, aucun droit sur `core`) protège contre les erreurs d'un
module, comme une requête sur la mauvaise table. Il ne protège pas contre un
module hostile. N'activez que des modules que vous avez relus. Dans le
processus de l'API, un module pourrait encore atteindre le code du socle :
à la compilation, `cargo-deny` interdit seulement à une crate de module de
dépendre d'une crate bosco autre que `bosco-contract`, ou d'un autre module,
et le reste est accepté.

Sur un cluster Postgres partagé avec d'autres applications, exécutez aussi
`REVOKE CONNECT ON DATABASE <base de bosco> FROM PUBLIC;`, pour que les
rôles extérieurs à bosco ne puissent pas se connecter à sa base.

## Activer des modules

Renseignez `BOSCO_MODULES` avec une liste de noms séparés par des virgules
(par exemple `BOSCO_MODULES=career`). Vide ou absent : aucun module.
Un nom inconnu arrête l'API au démarrage. L'image embarque sept modules :
`example-notes` (l'exemple détaillé plus bas), `tasks` (`docs/tasks.fr.md`), `surveys` (`docs/surveys.fr.md`), `budget` (`docs/budget.fr.md`), `dora` (`docs/dora.fr.md`), `feeds` (`docs/feeds.fr.md`) et `career`, dont les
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

1. Manifeste. Un module est une crate Rust, `bosco-module-<nom>`, qui exporte
   un `static ModuleManifest` et un type qui implémente le trait `Module`,
   tous deux de `bosco-contract` : `name` (mots en minuscules reliés par des
   tirets, 40 caractères au plus), `version`, `rights` (`ModuleRight` :
   `people:read`, `crypto`, `events:subscribe`, `jobs`, `public`, `ingest`),
   `events`, `jobs`,
   `purge`, et ses `migrations` embarquées. Les routes (`Module::routes`, un
   `Router` axum) sont montées sous `/api/modules/<nom>/`, pour les managers
   connectés uniquement. Une crate de module ne dépend d'aucune crate bosco
   hormis `bosco-contract` ; `deny.toml` le vérifie.
2. Contrat. Les hooks et les gestionnaires de routes reçoivent un
   `CoreContract` lié à un seul manager (les personnes du manager courant,
   identifiant et nom affiché seulement, plus, avec `find_person`,
   `managed_since`, le début du rattachement actuel du manager ;
   `manager_id()` ; `encrypt` et `decrypt` avec la clé du manager ;
   `teams()`, les équipes du manager, identifiant et nom, droit
   `people:read` ; `teams_of(person)`, les équipes du manager dont la
   personne est membre actuel, vide si la personne n'est pas managée
   actuellement, `people:read` ; `team_headcount(team)`, les membres actuels
   d'une équipe que vous possédez et gérez, `None` pour une équipe que vous
   ne possédez pas, `people:read` ; `currency()`, la `BOSCO_CURRENCY` de
   l'installation, sans droit ; les appels de 1:1, plus bas) et une
   `ModuleDatabase` (un pool sqlx sous le rôle propre du module). Un appel
   dont le droit manque au manifeste rend `ContractError::MissingRight`. Un
   module ne lit jamais les tables du socle.
3. Tables. Écrivez-les dans les migrations SQL du module sans préfixe de
   schéma : le framework crée le schéma `module_<nom>` et y fixe le
   `search_path` du rôle, donc la même migration atterrit dans le bon
   schéma. Interrogez-les avec des paramètres sqlx liés.
4. Erreurs de chiffrement. `encrypt` et `decrypt` peuvent rendre
   `ContractError::EncryptionNotConfigured` (l'installation n'a pas de clé
   maîtresse), `NoManagerKey` (le manager n'a pas encore créé sa clé),
   `decrypt` aussi `NotDecryptable` (le chiffré ne s'ouvre pas avec la clé de
   ce manager, par exemple une note écrite par un manager précédent), ou
   `PurposeTooLong` quand votre `purpose` dépasse `MAX_PURPOSE_LENGTH`
   (200 caractères, tous deux exportés par `bosco-contract`). L'usage
   désigne un enregistrement et sert à être conservé dans le journal
   d'audit : il reste court, `note:<uuid>` convient. Traitez les trois
   premières et répondez au manager par un message clair ; la dernière est
   un bogue du module.
5. Événements. Le champ `events` du manifeste liste les événements du socle
   que le module traite, et exige le droit `events:subscribe`. Le module
   implémente `Module::handle_event`. La v0 n'a qu'un événement,
   `person.handed-over` (`personId`, `previousManagerId`, `newManagerId`,
   identifiants seulement). Il est mis en file dans la transaction de
   transfert : un transfert annulé n'en met aucun. Le gestionnaire reçoit le
   contrat du manager précédent, qui ne retrouve plus la personne.
6. Tâches. Le champ `jobs` du manifeste liste les noms de tâche du module
   (mots en minuscules reliés par des tirets), et exige le droit `jobs`. Un
   module en met une en file avec `core.enqueue(name, data)` : `data` est un
   objet JSON de 64 Kio au plus. Il est stocké en clair dans
   `bosco_jobs.job` : le socle n'accepte donc que des nombres, des booléens,
   `null` et des chaînes UUID avec tirets (majuscules ou minuscules), sous
   des clés identifiants ASCII (une lettre d'abord, puis lettres, chiffres
   ou `_`, 64 octets au plus), à toute profondeur. Toute autre chaîne, chiffré
   compris, est refusée (`ContractError::JobDataNotIds`, un 500 simple en
   HTTP, sans rien renvoyer). Une tâche dont le gestionnaire la renvoie échoue définitivement, sans nouvel essai. Les nombres ne sont pas contrôlés : ne
   stockez jamais une valeur personnelle sous forme de nombre. `enqueue` refuse de mettre en file une tâche pour un
   manager effacé (401 `manager_gone`) ou dont les données nomment une
   personne effacée (404), et répond 503 `people_writes_busy`
   (`Retry-After: 5`) tant qu'une écriture sur les personnes tient le
   verrou ; un module qui tient ce verrou dans sa propre transaction (après
   `hold_manager`) met en file avec `enqueue_in(&mut transaction, name,
data)` (ou `enqueue_in_after(&mut transaction, name, data, delay)`, la tâche due
   après un délai, horloge de la base, pour un travail récurrent) : `enqueue` reprendrait le verrou sur une seconde connexion et
   pourrait attendre derrière une écriture sur les personnes en file. Le module implémente `Module::run_job`, qui s'exécute avec
   le contrat du manager qui a mis la tâche en file ; les données écrites par
   le module ne choisissent jamais le manager.
7. Gestionnaires. `handle_event` et `run_job` reçoivent `(input, core, db)`,
   où `core` est un `CoreContract` lié à un seul manager et `db` la
   `ModuleDatabase` du module. Le manifeste est vérifié au démarrage
   (`ModuleManifest::check`) : un nom de module invalide, un nom de tâche
   invalide ou un droit manquant arrête l'API.
8. Audit. Chaque `decrypt` écrit une ligne dans le journal d'audit du socle
   (manager, nom du module, finalité) avant de rendre le clair. La finalité
   est stockée telle quelle et conservée après l'effacement de la personne :
   elle ne doit jamais contenir de donnée personnelle. Nommez
   l'enregistrement par son identifiant, comme `note:<id>`, jamais par un
   nom ou un contenu. Si l'écriture échoue, `decrypt` rend
   `ContractError::AuditUnavailable` et aucun clair ; répondez 503 ou
   invitez le manager à réessayer. Aucune route ne lit encore ce journal.
9. Export RGPD. Un module surcharge `Module::export(person, core, db)`. Il
   s'exécute hors requête, quand le manager de la personne l'exporte
   (`GET /api/people/:id/export`), et `core` est un `CoreContract` lié à ce
   manager. Ce qu'il rend va sous `modules.<nom>` dans le fichier (`None`
   n'ajoute aucune section) ; seuls les modules activés sont sollicités.
   Déchiffrez par `core.decrypt` et omettez entièrement, sans chiffré, compte
   ni métadonnée, ce qu'il refuse avec `NotDecryptable`, `NoManagerKey` ou
   `EncryptionNotConfigured`. Les autres erreurs, défaillances de clé
   comprises, remontent et font échouer l'export. L'export tient des verrous
   d'effacement par personne, partagés (consultatifs, liés à la
   transaction), sur la personne exportée, le manager qui exporte et chaque
   manager de l'historique de rattachement de la personne, passés et
   présents, pris dans l'ordre des id ; le hook est en lecture seule,
   n'appelez jamais `CoreContract::hold_manager` ni `enqueue` depuis lui.
   Un effacement (manager, auto-effacement ou purge de rétention) prend
   d'abord le verrou de la personne effacée en exclusif, puis le verrou
   d'installation des écritures sur les personnes, chacun avec une attente
   de 5 s au plus, sinon 503 `people_writes_busy` (`Retry-After: 5`). Un
   export ne bloque donc aucune autre écriture sur les personnes (import
   CSV, passation, première connexion, effacement de toute personne que
   l'export ne montre pas) ; seul l'effacement d'une personne montrée par
   l'export l'attend, et l'export attend un tel effacement. Les anciens
   managers sont verrouillés car leur effacement supprime ou déplace des
   lignes que l'export montre (leurs 1:1, notes et enquêtes envoyées).
   Limite connue : un manager rattaché à la personne après la lecture de
   l'historique par l'export n'est pas verrouillé ; l'export peut alors
   montrer son rattachement sans ses lignes. Deux exports au plus tournent
   en même temps par processus API (plusieurs instances en font tourner deux
   chacune) ; un troisième attend une place jusqu'à 5 s, puis répond 503
   `exports_busy` (`Retry-After: 5`). L'étape module est bornée à 30 s,
   comme celle de l'effacement : au-delà, l'export échoue par un 500 simple
   (corps d'erreur interne générique ; `module_export_timeout` n'apparaît
   que dans le journal du serveur) et n'écrit aucune entrée d'audit.
10. Effacement RGPD. Un module qui détient des données sur des personnes doit
    surcharger `Module::erase(person, connection)`. Il reçoit une
    transaction sous le rôle propre du module, que le socle ouvre et borne,
    pas de contrat, et ne déchiffre rien. Il s'exécute quand
    `DELETE /api/people/:id` efface une personne, pour tous les modules
    compilés dans l'image, activés ou non (ignoré si le rôle ou le schéma du
    module n'a jamais été créé). Supprimez ce qui concerne la personne et ce
    qu'elle a écrit comme manager. Il doit être idempotent : une reprise le
    relance. Il s'exécute avant que le socle supprime quoi que ce soit,
    requêtes et attentes de verrou bornées à 5 s ; une erreur rendue ou un
    dépassement arrête l'effacement (503 `erasure_incomplete`), le socle
    reste intact et les modules déjà passés restent effacés. Gardez les
    données personnelles hors du message d'erreur. Qui manage encore
    quelqu'un ne peut pas être effacé (409 `still_manages`). Ne supprimez pas
    les notes 1:1 qu'un manager effacé a écrites sur d'autres personnes : voir
    le point suivant.
11. Reprise des notes RGPD. Un module qui stocke des notes 1:1 doit
    surcharger `Module::note_handover_subjects(author, connection)` (les
    personnes distinctes sur lesquelles portent les notes du manager) et
    `Module::note_handover_reencrypt(author, connection, reseal)` (rescellez
    chaque champ de chaque note via `reseal`, et enregistrez chaque note d'un
    coup : nouveaux chiffrés, nouveau propriétaire comme auteur, toujours
    archivée ; idempotent). `reseal` rend `None` pour un champ qui ne s'ouvre
    plus (altéré, ou scellé sous un autre objectif) : le socle l'a abandonné,
    donc le module doit vider ce champ, ou supprimer l'enregistrement qui le
    contient. Les deux s'exécutent avec le rôle du module, pour les modules
    activés ou non, avant tout hook d'effacement. Quand un manager est
    effacé, le socle rechiffre ses notes pour le manager actuel de chaque
    personne concernée, sous le même objectif lié au module, et écrit une
    ligne d'audit `reencrypt` par champ, ou une ligne `discard` sans contenu
    pour un champ abandonné. Toute autre panne de chiffrement (clé maître ou
    clé de manager cassée, ou champ d'une version de format que cette version
    ne lit pas) fait échouer l'effacement par un 503 et n'abandonne rien. Le
    nouveau propriétaire devient l'auteur et lit les notes quelle que soit la
    valeur de `ONE_ON_ONE_SHARING`. Il refuse par 409
    `notes_subject_unmanaged` (une personne n'a pas de manager actuel), 409
    `notes_owner_no_key` (ce manager n'a pas encore de clé : il la crée, puis
    l'effacement est relancé) ou 501 (chiffrement non configuré), avant toute
    suppression. Un échec après le déplacement de certaines notes les laisse
    déplacées ; une nouvelle tentative termine. Voir le trait `Module` dans
    `crates/bosco-contract/src/module/mod.rs`.
12. Rétention (facultative). Un module à données bornées dans le temps met le
    champ `purge` du manifeste à vrai et surcharge
    `Module::purge(older_than, db)` : supprimer les lignes du module plus
    anciennes que `older_than` et répondre combien sont parties. La purge
    quotidienne l'exécute avec le rôle propre du module, seulement pour un
    module que l'installation nomme dans
    `MODULE_RETENTION_DAYS=<module>:<jours>` ; nommer un module sans hook
    arrête l'API au démarrage. Il doit être idempotent et garder les données
    personnelles hors du message d'erreur (un échec est noté `failed=<code>`
    dans le journal d'audit). `example-notes`, `career`, `budget` et `dora` n'en déclarent
    aucun ; `tasks` purge les tâches faites ; `feeds` purge les articles lus.

## Crate, enregistrement et tests

- Crate : un membre du workspace sous `modules/<nom>`, nommé
  `bosco-module-<nom>` (copiez `modules/example-notes/Cargo.toml`). Elle
  dépend de `bosco-contract` et des bibliothèques qu'elle utilise (`sqlx`,
  `serde`, ...), d'aucune autre crate bosco (`deny.toml` les interdit).
- Enregistrement : ajoutez la crate aux dépendances de
  `crates/bosco-api/Cargo.toml`, son module statique à `REGISTERED_MODULES`
  dans `crates/bosco-api/src/modules.rs`, et son document OpenAPI dans
  `crates/bosco-api/src/openapi.rs`. Le registre est statique : aucun code
  de module n'est chargé hors du build, donc un nouveau module part dans une
  nouvelle image, et `BOSCO_MODULES` l'active ensuite.
- Migrations : des fichiers SQL dans `migrations/` avec un journal
  `migrations/meta/_journal.json`, une entrée par fichier (`idx`, `version`
  `"7"`, `when`, `tag` = le nom du fichier sans `.sql`, `breakpoints`
  `true`) ; voir `modules/career/migrations`. Le manifeste les embarque à la
  compilation (`include_str!`, `ModuleMigrations`), et un test unitaire
  vérifie que chaque entrée du journal est embarquée. Écrivez du SQL simple
  sans préfixe de schéma : le `search_path` est le schéma du module. Elles
  s'exécutent au démarrage avec le rôle du module.
- Écrans web et i18n : les écrans vivent dans l'application web (exemple :
  `apps/web/src/notes/`). Ils appellent les routes du module par le client
  typé généré (les routes sont dans le contrat OpenAPI, donc
  `pnpm openapi:check` les couvre), n'affichent l'écran que si
  `GET /api/modules` liste le module, et tirent chaque texte de
  `apps/web/src/i18n/locales/fr.json` et `en.json` (`pnpm i18n:check`).
- Tests : des tests d'intégration dans `crates/bosco-api/tests/` contre le
  Postgres du compose (exemples : `example_notes/`, `career/`), lancés par
  `cargo test`. Une base simulée ne compte pas.
- Hooks RGPD : `modules/example-notes/src/gdpr.rs` implémente l'export,
  l'effacement et la reprise des notes, branchés dans
  `modules/example-notes/src/lib.rs`.

## Notes de 1:1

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
gestionnaire le renvoie n'échoue pas : il repasse en attente jusqu'à ce
que la fenêtre libère une place (`retry_after_seconds`, de 1 s à 1 h), sa
tentative est rendue, et c'est journalisé en INFO. L'e-mail n'est jamais
abandonné pour cette raison, et le job repart du début. Envoyez donc un
seul e-mail par job (un job par destinataire) et marquez-le envoyé dans la
transaction de succès du job. Il exige `SMTP_URL` et `SMTP_FROM` (voir [le guide
d'installation](install.fr.md)).

Lecture de flux (contrat Rust). Droit `fetch` (aucune configuration) :
`fetch_feed(url, validators)` fait un GET HTTP gardé pour le module et
renvoie `FetchOutcome::NotModified` (304) ou `FetchOutcome::Body { bytes,
etag, last_modified, final_url }`. Passez dans `FeedValidators` l'`etag` et
le `last_modified` de la dernière lecture ; ils ne sont envoyés qu'à la
première URL. La garde s'applique à `CoreContract::fetch_feed` ; les modules sont du code
Rust de confiance, dans le processus et sans bac à sable : ils pourraient
ouvrir des sockets eux-mêmes et doivent passer par `fetch_feed` pour toute
URL fournie par un utilisateur. Elle n'autorise que http et https, pas d'identifiants dans l'URL,
chaque hôte (chaque redirection aussi) résolu et refusé sauf si toutes ses
adresses sont publiques (adresse de métadonnées cloud et 168.63.129.16 d'Azure
comprises), connexion épinglée sur les adresses vérifiées
(pas de DNS rebinding), pas de proxy, 3 redirections au plus (https vers http refusé), 16 résolutions de nom au
plus à la fois pour toute l'installation, 10 secondes
au total, un corps de 2 Mio au plus (lu au fil du flux), ni cookies ni
referer, `User-Agent: Bosco feed reader`. Un échec est
`ContractError::Fetch(FetchError)` : `InvalidUrl`, `ForbiddenAddress`,
`TooManyRedirects`, `InsecureRedirect`, `TooLarge`, `Timeout`, `Status(code)` ou `Network`. Les
textes sont fixes et ne contiennent pas l'URL : un module peut les afficher.

Pour une note sur une personne, utilisez les appels de 1:1 plutôt que
`encrypt` et `decrypt` simples ; ceux-ci refusent une finalité qui commence
par `one-on-one:`.

- `one_on_one_encrypt(person, plaintext, purpose)` rend `None` si le
  manager ne gère pas la personne. Le socle lie l'identifiant de la personne
  au chiffré.
- `one_on_one_decrypt(person, author, ciphertext, purpose)` rend
  `None` sauf si le socle autorise la lecture : l'auteur toujours ; avec
  `ONE_ON_ONE_SHARING` activé, aussi le manager actuel de la personne, pour
  les notes des managers précédents. Le socle choisit la clé de l'auteur.
  L'appel est audité comme `decrypt` : acteur, personne, et finalité
  `one-on-one:author:<idAuteur>:<finalité>`. Il rend
  `NotDecryptable` quand la note ne s'ouvre pas (déplacée vers un autre
  enregistrement, champ ou personne, ou altérée).
- `one_on_one_can_read(person, author)` dit si `decrypt` serait
  autorisé, selon la même règle, sans rien lire ni auditer. Servez-vous-en
  pour filtrer une liste avant de déchiffrer.
- Le plafond de 200 caractères de la finalité compte le préfixe
  `one-on-one:<personId>:` : une finalité de 1:1 fait donc 152 caractères au
  plus.

## Exemple complet : `example-notes`

`modules/example-notes` est un petit module à copier. Activez-le avec
`BOSCO_MODULES=example-notes`.

- Manifeste (`src/lib.rs`) : droits `people:read`, `crypto`,
  `events:subscribe` ; un module de routes, un gestionnaire d'événement.
- Hooks RGPD (`src/gdpr.rs`) : `export` rend les notes sur la personne que le
  manager qui exporte peut ouvrir par le déchiffrement de 1:1 (les siennes et,
  avec `ONE_ON_ONE_SHARING` activé, les notes archivées des managers
  précédents ; les notes indéchiffrables sont omises). `erase` supprime les
  notes sur la personne. La reprise des notes confie celles qu'elle a écrites
  comme manager au manager actuel de la personne concernée, rechiffrées et
  toujours archivées, au lieu de les supprimer.
- Table (`migrations/0000_notes.sql`) : l'identifiant de la personne, celui du
  manager auteur, le chiffré et un `archived_at`.
- Notes (`src/notes.rs`, `src/routes.rs`) : chiffrent et déchiffrent via les
  appels de 1:1, et traduisent `NoManagerKey` en 409 et
  `EncryptionNotConfigured` en 501.
- Gestionnaire d'événement (`handle_event` dans `src/lib.rs`) : sur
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

Pour un lien dans un e-mail, appelez `public_url()` sur le contrat (Rust,
aucun droit requis) : `PUBLIC_URL` en mode Google, `http://<HOST de la boucle
locale>:<PORT>` en mode local, sans barre finale. Ne construisez jamais un
lien depuis l'`Origin` ou le `Host` d'une requête.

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

## Routes d'ingestion (modules Rust)

Un module peut aussi recevoir des données d'un client machine, un pipeline
CI par exemple. Le manifeste déclare le droit `ingest`
(`ModuleRight::Ingest`) ; `Module::ingest_routes(db)` renvoie alors un
routeur monté sous `/api/ingest/modules/<nom>/`, sans session. Il se
comporte comme les routes publiques (limite d'écritures par IP propre,
plafond de 100 Kio, `no-store`, cookies retirés, pas de `CoreContract`,
chemin conservé tel quel), avec deux différences : pas de contrôle d'origine
(le mode local garde la règle de la boucle locale), et un jeton porteur est
exigé. Le cœur répond 401 (`WWW-Authenticate: Bearer`) avant tout code du
module, sauf si la requête porte exactement un
`Authorization: Bearer <jeton de 43 caractères>` ; il retire cet en-tête et
donne au handler une extension `IngestBearer(PublicTokenHash)` (aussi
`PublicTokenHash::of_bearer(&HeaderMap)`). Le module cherche l'empreinte
parmi les jetons qu'il a émis, séparés des jetons de lien, et répond le même
401 à un jeton inconnu ou révoqué.

## Sondages

Le module `surveys` envoie à chaque destinataire un lien privé pour répondre
anonymement à un sondage.

- Un sondage compte au plus 100 destinataires (422 `too_many_recipients`) et
  en exige au moins 3 pour s'ouvrir. Ce plafond garde un sondage dans la
  limite du noyau : 100 e-mails par manager et par heure.
- Les résultats (répartition, moyennes, textes libres) ne s'affichent
  qu'une fois le sondage clos (à la main ou jour de clôture passé) et à
  partir de 5 réponses, par sondage et par question. Tant qu'il est ouvert,
  seuls les compteurs envoyés, répondus et manquants s'affichent : des
  résultats en direct permettraient à un manager qui actualise entre deux
  réponses de deviner la réponse d'une personne.
- « Envoyer une relance » écrit à tous les destinataires, qu'ils aient
  répondu ou non, pour que le journal des e-mails ne révèle pas qui a
  répondu. Le message dit de l'ignorer si l'on a déjà répondu ; le lien d'un
  destinataire ayant répondu ne fonctionne plus. Une relance par sondage
  toutes les 24 heures. La relance d'un sondage de 100 personnes consomme
  tout le budget d'e-mails de l'heure.

## Reprises et arrêt

Un gestionnaire en échec est relancé 3 fois (4 tentatives en tout), avec un
délai exponentiel (5 s de base, doublé à chaque fois, plafonné à 300 s).
Chaque échec est enregistré et journalisé sous la forme d'un nom et d'un
message d'erreur : le texte de l'erreur de votre gestionnaire n'est pas
conservé, seul le message générique « The module's handler failed. » l'est
(une erreur de base de données ne garde que son code SQLSTATE) ;
diagnostiquez donc par les journaux propres à votre module, s'il en a ;
l'échec final est journalisé comme erreur. Une tâche au-delà du plafond
d'e-mails (`MailRateLimited`) n'est pas un échec : elle attend une place
libre sans consommer de tentative. Une tâche dont le manager n'est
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
  identifiant ; comme `enqueue` n'accepte que des identifiants comme chaînes,
  cette recherche couvre toute chaîne d'une tâche. L'export n'inclut pas ces lignes : il ne couvre que ce que
  rend `gdpr.export`.
- Un hook `gdpr.export` est borné à 30 s (500 simple ; `module_export_timeout` n'est que journalisé).
- Une écriture de note concurrente d'un effacement peut laisser une note
  orpheline : les écritures des modules ne prennent pas le verrou des
  personnes. Plus généralement, une écriture du manager qui efface, pendant
  l'effacement, peut y survivre (limite acceptée).
- Le texte libre qui nomme une personne (dans les notes d'une autre
  personne, par exemple) n'est pas effacé (limite acceptée).
