# Authentification

[English](authentication.en.md) · Français

Une installation de bosco sert une entreprise. Elle fonctionne dans l'un de
deux modes, choisi par `GOOGLE_AUTH_ENABLED` :

- **mode local** (par défaut) : un manager sur sa propre machine, sans
  connexion ;
- **mode Google** (`GOOGLE_AUTH_ENABLED=true`) : les managers se connectent
  avec leur compte Google Workspace ; bosco ne garde aucun mot de passe.

## Mode local (par défaut)

Pour un manager qui fait tourner bosco sur sa propre machine. Rien à
configurer hormis `DATABASE_URL`.

- Pas d'écran de connexion. Au démarrage, après les migrations, l'API crée
  un compte manager implicite s'il manque : e-mail `manager@localhost`, nom
  affiché « Local manager ». Toute requête agit au nom de ce compte ; aucun
  cookie n'est utilisé.
- `GET /api/auth/login`, `GET /api/auth/callback` et
  `POST /api/auth/logout` et `POST /api/auth/logout-everywhere` répondent 404. `GET /api/auth/me` renvoie le
  compte avec `"mode": "local"`.
- L'API n'écoute que sur `127.0.0.1`. `HOST` (facultatif) peut changer
  l'adresse, mais doit être une adresse IP de boucle locale (`127.0.0.1` ou
  `::1`) ; toute autre valeur empêche le démarrage.
- Seule l'origine de l'application elle-même est acceptée. Une requête
  reçoit 403 quand son en-tête `Host` n'est pas un nom de boucle locale,
  quand son en-tête `Origin` (s'il est envoyé) vaut autre chose
  qu'exactement `http://<Host>` (un autre port ou un autre nom de boucle
  locale est une autre origine, donc refusé aussi), quand le navigateur la
  marque `Sec-Fetch-Site: cross-site`, ou quand elle porte
  `X-Forwarded-For`, `Forwarded` ou `Via` (elle est passée par un proxy).
  Cela protège des autres sites ouverts dans le même navigateur (CSRF,
  DNS rebinding).
- En développement (`pnpm dev`), le serveur de dev Vite réécrit `Origin` en
  celle de l'API pour les pages qu'il sert lui-même en boucle locale :
  l'application web continue de fonctionner sur son propre port.

Limites :

- Tout utilisateur du système local, et tout programme qui tourne sur la
  machine, peut agir en tant que manager : aucune requête n'est
  authentifiée. Le mode local vaut pour une personne par machine ;
  sur une machine partagée, utiliser le mode Google.
- Le mode se choisit une fois par installation : en changer rend
  inaccessibles les comptes de l'autre mode, et leurs données.
- Dans un conteneur, le mode local se lance avec
  `docker compose up -d bosco-local` (Linux uniquement : réseau de l'hôte,
  le port est donc celui de la machine). À réserver à une machine
  mono-utilisateur ; ne jamais exposer le port au-delà de `127.0.0.1`.
- Ne jamais placer un reverse proxy, ni un serveur de dev exposé sur le
  réseau local, devant le mode local : quiconque le joindrait serait le
  manager.

### Dans l'application web

Le panneau Compte de la page Paramètres (`#settings`) affiche « Vous travaillez en tant
que Local manager (mode local) ». Pas de lien de connexion, ni de bouton de
déconnexion.

## Mode Google

Mettre `GOOGLE_AUTH_ENABLED=true` pour une installation partagée par les
managers de l'entreprise. La suite de ce guide décrit ce mode.

### Qui peut se connecter

Tout compte Google du domaine Workspace de l'entreprise
(`GOOGLE_WORKSPACE_DOMAIN`) dont l'e-mail est vérifié se connecte comme
manager : son compte est créé à sa première connexion. Ni administrateur,
ni invitation, ni rôle. Le domaine est vérifié sur la claim `hd` de l'ID
token Google, pas sur le suffixe de l'e-mail : une adresse Gmail
personnelle ou un compte d'un autre Workspace ne peut pas entrer.

### Créer le client OAuth Google

Dans la [console Google Cloud](https://console.cloud.google.com/) :

1. Créer un projet dans l'organisation Workspace de l'entreprise.
2. Écran de consentement OAuth : type d'utilisateur « Interne » (seuls les
   comptes de l'organisation peuvent consentir).
3. Identifiants > Créer des identifiants > ID client OAuth, type
   d'application « Application Web ».
4. URI de redirection autorisé : `<PUBLIC_URL>/api/auth/callback`, par
   exemple `https://bosco.example.com/api/auth/callback`.
5. Copier l'ID client et le code secret du client dans l'environnement de
   l'API.

### Configuration

L'API lit ces variables (exemple dans `apps/api/.env.example`). Avec
`GOOGLE_AUTH_ENABLED=true`, elle refuse de démarrer si l'une manque ou est
invalide. En mode local, seule `DATABASE_URL` est obligatoire, et une
variable Google renseignée empêche le démarrage avec un message qui la
nomme, plutôt que d'être ignorée.

| Variable                  | Valeur                                                                                        |
| ------------------------- | --------------------------------------------------------------------------------------------- |
| `DATABASE_URL`            | la base Postgres                                                                              |
| `GOOGLE_AUTH_ENABLED`     | `true` pour le mode Google ; absente ou `false` pour le mode local                            |
| `PUBLIC_URL`              | origine publique de l'installation, sans chemin ; `https`, sauf sur `localhost`               |
| `GOOGLE_CLIENT_ID`        | l'ID du client OAuth                                                                          |
| `GOOGLE_CLIENT_SECRET`    | le code secret du client OAuth                                                                |
| `GOOGLE_WORKSPACE_DOMAIN` | le domaine Workspace de l'entreprise, par ex. `example.com` ; labels de 63 caractères au plus |

`HOST` est facultatif dans ce mode : absent, l'API écoute sur toutes les
interfaces.

Au démarrage, l'API applique les migrations en attente avant d'écouter (voir
le [guide de la base de données](database.fr.md)).

### Routes

- `GET /api/auth/login` : redirige vers Google (flux authorization code
  avec PKCE). Avec `?silent=1`, la requête à Google ajoute `prompt=none`
  (mêmes state, nonce, PKCE, indice `hd` et contrôles) : Google répond sans
  rien afficher, ou par une erreur.
- `GET /api/auth/callback` : Google redirige ici. En cas de succès, le
  navigateur reçoit un cookie de session et revient sur l'application web.
  En cas d'échec, il revient sur l'application web avec
  `?auth_error=denied` (compte non autorisé : mauvais domaine, e-mail non
  vérifié, ou e-mail déjà détenu par un autre compte Google) ou
  `?auth_error=failed` (l'échange avec Google a échoué, ou une erreur de
  base de données pendant la connexion ; seuls le nom et le code de
  l'erreur sont journalisés). Aucun des deux ne
  crée de compte ni de session.
  Après un démarrage silencieux, les erreurs Google `login_required`,
  `interaction_required`, `consent_required` et
  `account_selection_required`, ou un compte refusé par les contrôles de
  domaine, ramènent le navigateur sur l'application web déconnecté, sans
  `auth_error`. Les erreurs de Google ne sont lues qu'une fois le state
  vérifié : un rappel falsifié reçoit toujours `?auth_error=failed`, et
  toute autre erreur le conserve aussi.
  La revendication `name` de Google ne devient le nom affiché que si elle
  respecte la règle de nom des personnes (sans espaces en bordure, 1 à 200
  caractères, une lettre ou un chiffre, aucun caractère de contrôle ou de
  format sauf ZWJ et ZWNJ) ; sinon le nom affiché est l'e-mail et la
  connexion se poursuit.
- `GET /api/auth/me` : le manager connecté (`id`, `email`, `displayName`,
  `personId`, la personne liée au compte ou null, et `"mode": "google"`), ou 401.
- `POST /api/auth/logout` : supprime la session et efface le cookie ;
  répond 204. Refusé en 403 sauf si l'en-tête `Origin` vaut `PUBLIC_URL`.
- `POST /api/auth/logout-everywhere` : supprime toutes les sessions du compte
  connecté (tous navigateurs et appareils) et efface le cookie ; répond 204.
  401 sans session valide ; 403 sauf si l'en-tête `Origin` vaut `PUBLIC_URL`.

Toute requête d'écriture (toute méthode sauf `GET`, `HEAD` et `OPTIONS`)
vers une route connectée suit la même règle : son en-tête `Origin` doit
valoir `PUBLIC_URL`, sinon 403 (protection contre le CSRF).

Les écritures (`POST`, `PUT`, `PATCH`, `DELETE`) d'une route connectée
comptent aussi pour le compte : au-delà de 60 dans une fenêtre fixe de
60 secondes, l'API répond 429 avec `Retry-After`. Les lectures ne sont
jamais comptées. La limite est fixe (aucun réglage) et tenue en mémoire :
elle suppose une seule instance d'API par installation. Le premier refus
d'une fenêtre journalise un avertissement avec l'identifiant du compte.

### Dans l'application web

Le panneau Compte de la page Paramètres (`#settings`) demande à `GET /api/auth/me` qui est
connecté :

- déconnecté (401) : un lien « Se connecter avec Google » vers
  `/api/auth/login` ;
- connecté : le nom et l'e-mail du manager, et un bouton « Se déconnecter »
  (`POST /api/auth/logout`), qui ramène à l'état déconnecté ; un bouton « Se déconnecter partout »
  (`POST /api/auth/logout-everywhere`) fait de même pour toutes les sessions ; si l'un des appels échoue, le panneau
  redemande `GET /api/auth/me` et affiche l'état déconnecté si la réponse est
  401, sinon une alerte d'échec ;
- quand `personId` est renseigné : « Exporter mes données » (les deux modes)
  et, en mode Google seulement, « Supprimer mon compte et mes données »,
  après une confirmation ; en cas de succès, le manager est déconnecté.
  En mode local, l'API le refuse aussi :
  `DELETE /api/people/{id}` sur la personne du manager implicite répond 409
  `local_self_erasure` et ne supprime rien ;
- après une connexion refusée, `?auth_error=denied` affiche « Ce compte
  n'est pas autorisé à se connecter à cette installation. » et
  `?auth_error=failed` affiche « La connexion a échoué. Veuillez
  réessayer. » ; le paramètre est ensuite retiré de la barre d'adresse,
  pour qu'un rechargement ne l'affiche pas de nouveau.

Si la vérification échoue (erreur réseau, 5xx, 403), le panneau affiche
seulement « Impossible de vérifier votre session. Veuillez réessayer plus
tard. », sans lien ni bouton.

L'application web appelle l'API par des URL relatives uniquement : l'API la
sert (le serveur de dev Vite relaie `/api`), donc chaque appel est de même
origine, ce dont dépendent le cookie de session et la vérification de
`Origin`.

### Sessions

Le cookie de session (`__Host-bosco_session`) est HttpOnly, Secure et
SameSite=Lax. Une session dure 1 heure à partir de la connexion, durée
fixe (aucun réglage) : l'utiliser ne la prolonge pas, et le `Max-Age` du
cookie vaut 3600. Les sessions vivent en base, donc se déconnecter les
révoque. Les sessions de plus d'une heure sont purgées à chaque connexion.
Les sessions ouvertes avant la mise à jour vers cette version cessent de
fonctionner une heure après leur création (vérifié à la recherche de la
session ; aucune migration). Une nouvelle connexion met fin à la session
que le navigateur détenait avant.

Quand l'API répond 401, un navigateur où un manager s'est connecté avec
Google (marqueur `bosco.googleSignedIn` dans `localStorage`, posé quand
`/api/auth/me` répond en mode Google, effacé à la déconnexion) passe par
`/api/auth/login?silent=1`, au plus une fois toutes les 5 minutes pour
tout le navigateur (`bosco.silentSignInAt`) ; pendant ce délai il reste sur
le panneau déconnecté. La section (tout hash simple `#mot` : `#people`, `#person-<id>`,
`#teams`, `#plan-builder`, `#settings`) est restaurée ensuite. Jamais sur `/s`
(la page de réponse des questionnaires), et un jeton de lien n'est jamais gardé
comme section.
Le lien « Se connecter avec Google » garde la page de la même façon : le hash
est enregistré dans `sessionStorage` (`bosco.returnHash`) uniquement, jamais
envoyé au serveur ; une connexion ouverte dans un nouvel onglet arrive sur
Aujourd'hui.
Un formulaire à moitié rempli est perdu quand la session expire.

## Mise à jour

Le mode local est celui par défaut. Une installation qui renseignait déjà
les variables Google doit ajouter `GOOGLE_AUTH_ENABLED=true` avant la mise à
jour : sans elle, la nouvelle version refuse de démarrer.

## Limites connues / reporté (mode Google)

- « Se déconnecter » ne termine que la session courante ; « Se déconnecter
  partout » les termine toutes. Une connexion déjà en cours sur un autre
  appareil au moment où « Se déconnecter partout » est pressé peut encore
  aboutir : c'est une nouvelle connexion, après la révocation.
- « Se déconnecter partout » termine toutes les sessions côté serveur,
  mais un autre navigateur du même manager qui garde le marqueur et une
  session Google active se reconnecte silencieusement à son prochain 401,
  sans clic. Pour couper un appareil, s'y déconnecter aussi de Google, ou
  suspendre le compte Google.
- Un manager qui quitte l'entreprise (compte Google suspendu ou retiré du
  domaine) perd l'accès en moins d'1 heure : la session expire, et la
  reconnexion silencieuse est refusée.
- Les cookies de session sont Secure : l'installation doit donc être servie
  en HTTPS (`localhost` excepté).
