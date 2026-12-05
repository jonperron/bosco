# Module Carrière

Le module Carrière garde vos 1:1 avec les personnes que vous managez. La
tranche 1 couvre les 1:1, par l'API et l'écran « Mes personnes ». La tranche 2
(objectifs) a son API et l'écran « Objectifs » de « Mes personnes ».

## Activation

Définissez `BOSCO_MODULES=career` (voir [modules](modules.fr.md)). Les routes
sont sous `/api/modules/career/`, pour les managers connectés. L'installation
doit avoir une clé maîtresse et chaque manager sa propre clé, car les notes
sont chiffrées.

## L'écran des 1:1

Quand le module est activé, la page de chaque personne (ouverte depuis « Mes personnes ») a un bouton
« 1:1 » (aucun si le module est désactivé ; l'écran lit les modules activés dans `GET /api/modules`). Il
affiche :

- « Démarrer un 1:1 », qui crée un 1:1 quand aucun n'est prévu à partir
  d'aujourd'hui ;
- le 1:1 en cours : ordre du jour (ajout, déplacement vers le haut ou le bas,
  suppression), notes privées et résumé partagé (enregistrés avec
  Enregistrer), et actions (ajout, case à cocher) ;
- les 1:1 passés, ouverts en lecture seule. Les 1:1 archivés d'un manager
  précédent n'apparaissent que si l'API les renvoie (partage des 1:1, voir
  Transfert).

Les codes d'erreur de l'API sont affichés en messages traduits. Le
chiffrement exige la clé maîtresse et votre propre clé (panneau Clé de
chiffrement).

## L'écran des objectifs

Quand le module est activé, la page de chaque personne a aussi un
bouton « Objectifs », qui ouvre la région « Objectifs de <nom> » :

- un sélecteur d'année (cette année et les quatre précédentes) et « n sur m
  atteints » pour l'année affichée ;
- la note « La progression n’est jamais agrégée dans les
  indicateurs d’équipe. » ;
- une carte par objectif : titre, pastille de statut (En bonne voie, À
  risque, Atteint, Reporté), échéance ou « Sans échéance », date de
  définition, barre de progression, et résultats clés (ajout, suppression) ;
- « Abordé dans n 1:1 » : les 1:1 liés par date, chacun avec un bouton
  Délier (un 1:1 que vous ne pouvez pas ouvrir apparaît comme « Un 1:1 que
  vous ne pouvez pas ouvrir »), et un sélecteur pour lier un des 1:1 actifs de
  la personne (non archivés, écrits par vous pendant votre rattachement
  actuel) ;
- un formulaire Modifier (titre, échéance, statut, progression 0-100) et
  « + Ajouter un objectif » pour l'année affichée.

Non proposés : supprimer un objectif (l'API n'a pas de route pour cela),
modifier le texte d'un résultat clé (l'API le permet, l'écran ne l'utilise pas
encore) et les années au-delà de quatre ans en arrière. Les erreurs
`objective_not_found` et `one_on_one_not_linkable` sont affichées en messages
traduits.

## La vue Aujourd'hui

Quand le module est activé, la page Aujourd'hui (accueil, sans ancre) affiche deux cartes. « Prochains
1:1 » liste les 1:1 à partir d'aujourd'hui (s'il n'y en a aucun à venir, elle
devient « Derniers 1:1 », du plus ancien au plus récent). « À traiter » liste
les personnes sans 1:1 avec vous depuis 4 semaines ou plus, ou jamais ; les
1:1 d'un manager précédent ne comptent pas.

## Ce qui est stocké

Par 1:1 avec une personne : notes privées, résumé partagé, ordre du jour et
actions. Chaque champ de chaque ligne est chiffré avec la clé de l'auteur,
sous sa propre finalité : une valeur stockée ne peut pas être échangée avec
une autre.

Routes : `GET`/`POST people/:personId/one-on-ones`, `GET`/`PATCH
one-on-ones/:id`, ordre du jour (`POST one-on-ones/:id/agenda`, `PUT
.../agenda/order`, `DELETE .../agenda/:itemId`) et actions (`POST
.../action-items`, `PATCH .../action-items/:itemId`). La référence générée est
`apps/api/openapi.json`.

Par personne et par année, des objectifs : titre, échéance, statut (`on_track`,
`at_risk`, `done`, `carried_over`), avancement et jusqu'à 20 résultats clés
ordonnés. Ils ne sont pas chiffrés et suivent la personne quand le manager
change ; seul le manager actuel y accède (404 sinon). `closed_on` est posé
quand le statut devient `done` ou `carried_over`, conservé tant qu'il reste
clos, et effacé sinon. Un objectif peut être lié à un 1:1, seulement
s'il est actif, le vôtre, avec la même personne et écrit pendant votre
rattachement actuel à elle. Un 1:1 archivé, celui d'une autre personne ou d'un
rattachement antérieur est refusé avec `one_on_one_not_linkable` ; la
suppression du lien marche aussi sur un 1:1 archivé. Les tables viennent de la
migration `0003_objectives`.

Routes : `GET people/:personId/objectives?year=` (année obligatoire,
2000-2100), `POST people/:personId/objectives`, `PATCH objectives/:id`,
résultats clés (`POST objectives/:id/key-results`, `PATCH`/`DELETE
.../key-results/:resultId`) et liens (`PUT`/`DELETE
objectives/:id/one-on-ones/:oneOnOneId`).

## Transfert

Quand une personne est transférée, les 1:1 du manager précédent sont archivés
et passent en lecture seule. Leur auteur continue de les lire. Le successeur
ne les lit que si le partage des 1:1 est activé pour cette personne ; le
journal d'audit nomme alors le successeur comme lecteur. La liste ne montre
que les 1:1 que le socle vous laisserait ouvrir (`one_on_one_can_read`).

Un 1:1 est en lecture seule quand son auteur n'est pas le manager actuel de
la personne, ou qu'il précède son rattachement actuel. Le module le déduit du
socle à chaque lecture ; l'événement `person.handed-over` ne fait qu'inscrire
`archived_at`.

## Export RGPD

L'export d'une personne contient les 1:1 que le manager qui exporte peut
ouvrir, déchiffrés. Les autres sont laissés de côté. Il liste aussi les
objectifs de la personne, toutes années, en clair, sous la clé `objectives`, et
contient `placement`, `assessments`, `skillsToGrow` et `trainingItems` de la
personne (voir [plan de formation](training-plan.fr.md)), à côté des 1:1 et des
traces d'édition des parcours.

## Effacement RGPD

Quand une personne est effacée (`DELETE /api/people/:id`), le module supprime
ses objectifs (avec leurs résultats clés et leurs liens), les 1:1 qui la
concernent, avec leur ordre du jour et leurs actions, ainsi que son placement,
ses évaluations, ses compétences à développer et ses formations. Les budgets
d'équipe ne sont pas des données personnelles et restent. Les 1:1 qu'elle a
écrits comme manager ne sont pas supprimés : voir ci-dessous. Les parcours
restent : pour les parcours,
niveaux, compétences et cellules qu'elle a modifiés en dernier, `edited_by`
passe à null. Qui manage encore quelqu'un ne peut pas être effacé (409
`still_manages`) : transférez d'abord.

Les 1:1 qu'un manager effacé a écrits sur d'autres personnes sont conservés.
Avant que tout module supprime quoi que ce soit, le socle rechiffre chacun
(tous les champs, ordre du jour et actions) pour le manager actuel de la
personne concernée. Ce manager devient l'auteur de la note, qui reste
archivée (lecture seule) ; il la lit comme sa propre note, quelle que soit la
valeur de `ONE_ON_ONE_SHARING`. Chaque champ rechiffré écrit une ligne
`reencrypt` dans le journal d'audit. L'effacement est refusé, avant toute
suppression, par un 409 `notes_subject_unmanaged` quand une personne
concernée par ces notes n'a pas de manager actuel (rattachez-la à un
manager, ou effacez-la, d'abord), et par un 409 `notes_owner_no_key` quand
ce manager n'a pas encore de clé de chiffrement (il la crée, puis l'effacement
est relancé).
La clé du manager effacé n'est supprimée qu'une fois toutes les notes
déplacées. Si un échec survient après le déplacement de certaines notes,
elles restent déplacées et la personne n'est pas effacée ; une nouvelle
tentative termine le travail.

Un champ qui ne s'ouvre plus (altéré, ou scellé sous un autre objectif) est
abandonné au lieu de bloquer l'effacement : les notes privées ou le résumé
partagé sont vidés, un point d'ordre du jour ou une action est supprimé. Le
journal d'audit reçoit une ligne `discard` sans contenu. Toute autre panne
de chiffrement (clé maître ou clé de manager cassée, ou champ d'une version de format que
cette version ne lit pas) fait échouer
l'effacement par un 503 et n'abandonne rien.

Limites acceptées : une écriture du manager qui efface, pendant l'effacement,
peut y survivre, et le texte libre qui nomme une personne (dans les notes
d'une autre personne, par exemple) n'est pas effacé.

## Codes d'erreur

Codes stables, non traduits, dans le champ `code` de la réponse :

- `person_not_managed`, `one_on_one_not_found`, `item_not_found`,
  `objective_not_found` (404) ;
- `one_on_one_read_only` (archivé, ou pas le vôtre), `agenda_changed` (l'ordre
  doit lister chaque élément une fois), `too_many_items`, `one_on_one_not_linkable`,
  `no_manager_key`, `one_on_one_unreadable` (données stockées qui ne s'ouvrent pas : déplacées
  ou altérées) (409) ;
- `encryption_not_configured` (501).
