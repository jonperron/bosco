# Module Veille (feeds)

Le module Veille suit les flux RSS, Atom et JSON que vous choisissez, et liste
leurs derniers articles au même endroit. Les flux sont personnels : seul le
manager qui a ajouté un flux le voit, avec ses articles. Il garde du contenu
public, aucune donnée sur les personnes que vous gérez.

## Activation

Renseignez `BOSCO_MODULES=...,feeds` (voir [modules](modules.fr.md)). Les
routes sont sous `/api/modules/feeds/`, pour les managers connectés. Droits :
`jobs` (l'actualisation toutes les heures) et `fetch` (la récupération
sortante gardée du cœur).

## Flux

- Ajoutez un flux par son adresse (`POST feeds {url}`). Une adresse mal
  formée, non http(s), contenant des identifiants ou de plus de 2000
  caractères est refusée en 400 (validation de la requête, avant toute
  récupération). Un fragment d'URL (`#...`) est retiré avant l'enregistrement
  de l'adresse : il ne crée donc pas un second flux.
- Une adresse bien formée est ensuite récupérée tout de suite : un mauvais
  flux est refusé sur place, en 422 avec un `code` : `invalid_url`,
  `forbidden_address`, `insecure_redirect`, `too_many_redirects`, `too_large`,
  `timeout`, `http_status` (avec `status`), `network` ou `not_a_feed`.
- 409 `feed_exists` si vous suivez déjà cette adresse ; 409 `too_many_feeds`
  au-delà de 50 flux.
- `PATCH feeds/{id}` accepte `title` et `paused` ; reprendre un flux
  l'actualise aussitôt. `DELETE feeds/{id}` supprime le flux et ses articles.
- `POST feeds/{id}/refresh` actualise maintenant (202). Une fois par minute et
  par flux : sinon 429 `refresh_too_soon` avec `Retry-After`. Un flux en pause
  répond 409 `feed_paused`.
- Le flux d'un autre manager répond 404 `feed_not_found`.

## Articles

- `GET items?feed=&unread=` liste les 500 plus récents. `POST items/read` avec
  `{ids}` ou `{feed}` marque des articles lus et répond `{marked}`.
- Un article est identifié par son `guid`, sinon son lien. Le texte est brut
  (HTML retiré ; résumé de 2000 caractères au plus). Le lien n'est gardé que
  s'il est en http ou https.
- Un flux garde ses 200 articles les plus récents ; les entrées de plus de 90
  jours ne sont pas stockées.

## Actualisation

Une tâche toutes les heures actualise chaque flux, par requête conditionnelle
(ETag, Last-Modified) : un flux inchangé coûte peu. Après 24 échecs de suite,
le flux est mis en pause et affiche son dernier `code` d'erreur ; reprenez-le
pour réessayer. Chaque actualisation supprime les articles lus de plus de 90
jours.

## Rétention et RGPD

- Purge : `MODULE_RETENTION_DAYS=feeds:<jours>` supprime les articles lus de
  plus de ce nombre de jours, jamais ceux de moins de 90 jours.
- L'export qu'un manager fait de lui-même contient `modules.feeds = {feeds:
[{url, title}]}`, sans les articles. Effacer un manager supprime ses flux et
  ses articles.
- Rien sur les personnes que vous gérez, donc pas de transfert.
- Stockage en clair : le contenu est public.

## Page

Ouvrir `#feeds` (entrée « Veille » de la barre latérale, seulement quand le
module `feeds` est activé ; sinon l'adresse retombe sur la vue du jour).

- À lire : les articles non lus, du plus récent au plus ancien, avec un filtre
  par flux. Marquer un article lu, ou tous ceux d'un flux (tous les articles
  affichés quand aucun flux n'est choisi). Le lien d'un article ouvre le site
  source dans un nouvel onglet, et seuls les liens http(s) sont proposés. Le
  résumé est affiché en texte brut.
- Vos flux : suivre un flux par son adresse (l'API le récupère une fois ;
  chaque code d'erreur a son message : adresse invalide, adresse privée ou
  locale refusée, redirection de https vers http, trop de redirections, trop
  volumineux, délai dépassé, erreur HTTP avec son statut, injoignable, pas un
  flux, déjà suivi, maximum atteint). Renommer, mettre en pause ou reprendre,
  actualiser maintenant (au plus une fois par minute et par flux), et
  supprimer après confirmation. Chaque flux affiche sa dernière erreur de
  récupération.
- Accueil : une carte « À traiter : veille » montre le nombre d'articles non
  lus et renvoie vers la page.
