# Modules

Un module ajoute une fonctionnalité de management à bosco sans toucher au
socle. C'est du code maison, relu, compilé dans l'image Docker.

## Modèle de menace (décidé le 2026-11-30)

Les modules sont de confiance. Un module tourne dans le même processus Node
que l'API : il peut tout ce que l'API peut. Le rôle Postgres propre à chaque
module (son schéma, aucun droit sur `core`) protège contre les erreurs d'un
module, comme une requête sur la mauvaise table. Il ne protège pas contre un
module hostile. N'activez que des modules que vous avez relus.

Sur un cluster Postgres partagé avec d'autres applications, exécutez aussi
`REVOKE CONNECT ON DATABASE <base de bosco> FROM PUBLIC;`, pour que les
rôles extérieurs à bosco ne puissent pas se connecter à sa base.

## Activer des modules

Renseignez `BOSCO_MODULES` avec une liste de noms séparés par des virgules
(par exemple `BOSCO_MODULES=example-notes`). Vide ou absent : aucun module.
Un nom inconnu arrête l'API au démarrage. Un module désactivé n'est pas
monté : ses routes répondent 404, son schéma et ses lignes restent.

## Droits au déploiement

Au démarrage, l'API crée pour chaque module activé un rôle Postgres et un
schéma `module_<nom>`. Donc :

- l'utilisateur de `DATABASE_URL` a besoin de `CREATEROLE` et de `CREATE` sur
  la base (l'utilisateur Postgres du compose a déjà les deux) ;
- `DATABASE_URL` doit contenir le mot de passe de cet utilisateur quand des
  modules sont activés : les mots de passe des rôles de module en dérivent,
  et l'API refuse de démarrer sans lui.

Le socle fait aussi tourner pg-boss, sa file de tâches, dans le schéma
`pgboss`. Le même utilisateur de base le crée et le migre au démarrage (il a
déjà besoin de `CREATE` sur la base), après les migrations du socle et des
modules et la vérification de la clé maîtresse. Les modules n'ont aucun accès
à pg-boss, et les rôles de module ne peuvent pas lire le schéma `pgboss`.

## Écrire un module

1. Manifeste. Exportez un `ModuleManifest` de `@bosco/module-sdk` : `name`
   (mots en minuscules reliés par des tirets, 40 caractères au plus),
   `version`, `rights` (`people:read`, `crypto`), `controllers`, `providers`
   optionnels, et le chemin absolu du dossier `migrationsFolder` de Drizzle.
   Les routes sont montées sous `/api/modules/<nom>/`, pour les managers
   connectés uniquement. Un module ne dépend d'aucun paquet `@bosco/*`
   hormis `@bosco/module-sdk` ; un test le vérifie.
2. Contrat. Les services injectent `CORE_CONTRACT` (les personnes du manager
   courant, identifiant et nom affiché seulement ; `encrypt` et `decrypt`
   avec la clé du manager) et `MODULE_DATABASE` (un client Drizzle sous le
   rôle propre du module). Un appel dont le droit manque au manifeste lève
   une erreur. Un module ne lit jamais les tables du socle.
3. Tables. Déclarez-les avec un simple `pgTable('item', ...)`, jamais avec
   `pgSchema` : le framework crée le schéma `module_<nom>` et y fixe le
   `search_path` du rôle, donc la même table et la même migration atterrissent
   dans le bon schéma.
4. Erreurs de chiffrement. `encrypt` et `decrypt` peuvent rejeter avec
   `EncryptionNotConfiguredError` (l'installation n'a pas de clé maîtresse),
   `NoManagerKeyError` (le manager n'a pas encore créé sa clé), ou
   `PurposeTooLongError` quand votre `purpose` dépasse `MAX_PURPOSE_LENGTH`
   (200 caractères, tous deux exportés par `@bosco/module-sdk`). L'usage
   désigne un enregistrement et sert à être conservé dans le journal
   d'audit : il reste court, `note:<uuid>` convient. Attrapez les deux
   premières et répondez au manager par un message clair ; la troisième est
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
   plus. Il est stocké en clair dans pg-boss : n'y mettez que des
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

## Reprises et arrêt

Un gestionnaire en échec est relancé 3 fois, avec un délai exponentiel (5 s
de base, plafonné à 300 s). Chaque échec est journalisé avec le nom et le
message de l'erreur : gardez donc les données personnelles hors des messages
d'erreur ; l'échec final est journalisé comme erreur. pg-boss démarre en 60 s
au plus, et s'arrête proprement (10 s) avant la fermeture du pool de base du
socle.

Un module désactivé n'a aucun worker et ne reçoit aucun nouvel événement. Ses
tâches en file restent (rétention de 10 ans) et s'exécutent quand le module
est réactivé.

## Limites connues

- pg-boss envoie un `NOTIFY` Postgres portant le nom de la file
  (`bosco-module.<nom>`, sans données). Tout rôle qui peut faire `LISTEN`
  dans la base le voit.
- Les lignes de `pgboss.job` portent l'identifiant du manager et les données
  du module. L'export et la suppression RGPD ne les couvrent pas encore
  (lot 8).
