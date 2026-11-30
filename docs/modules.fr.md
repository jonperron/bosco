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
   `EncryptionNotConfiguredError` (l'installation n'a pas de clé maîtresse)
   ou `NoManagerKeyError` (le manager n'a pas encore créé sa clé).
   Attrapez les deux et répondez au manager par un message clair.
