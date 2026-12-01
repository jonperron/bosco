# Module Carrière

Le module Carrière garde vos 1:1 avec les personnes que vous managez. La
tranche 1 est l'API seule ; les écrans web viennent ensuite.

## Activation

Définissez `BOSCO_MODULES=career` (voir [modules](modules.fr.md)). Les routes
sont sous `/api/modules/career/`, pour les managers connectés. L'installation
doit avoir une clé maîtresse et chaque manager sa propre clé, car les notes
sont chiffrées.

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

## Transfert

Quand une personne est transférée, les 1:1 du manager précédent sont archivés
et passent en lecture seule. Leur auteur continue de les lire. Le successeur
ne les lit que si le partage des 1:1 est activé pour cette personne ; le
journal d'audit nomme alors le successeur comme lecteur. La liste ne montre
que les 1:1 que le socle vous laisserait ouvrir (`oneOnOne.canRead`).

Un 1:1 est en lecture seule quand son auteur n'est pas le manager actuel de
la personne, ou qu'il précède son rattachement actuel. Le module le déduit du
socle à chaque lecture ; l'événement `person.handed-over` ne fait qu'inscrire
`archived_at`.

## Export RGPD

L'export d'une personne contient les 1:1 que le manager qui exporte peut
ouvrir, déchiffrés. Les autres sont laissés de côté.

## Effacement RGPD

Quand une personne est effacée (`DELETE /api/people/:id`), le module supprime
les 1:1 qui la concernent et ceux qu'elle a écrits comme manager, avec leur
ordre du jour et leurs actions. Les parcours restent : pour les parcours,
niveaux, compétences et cellules qu'elle a modifiés en dernier, `edited_by`
passe à null. Qui manage encore quelqu'un ne peut pas être effacé (409
`still_manages`) : transférez d'abord.

Pour l'instant, les 1:1 d'un manager effacé sont supprimés. Une suite est
prévue : les rechiffrer pour le manager actuel de la personne et les garder
archivés ; l'effacement sera alors refusé (409) tant qu'une personne
concernée par ces notes n'a pas de manager actuel. Ce n'est pas encore fait.

## Codes d'erreur

Codes stables, non traduits, dans le champ `code` de la réponse :

- `person_not_managed`, `one_on_one_not_found`, `item_not_found` (404) ;
- `one_on_one_read_only` (archivé, ou pas le vôtre), `agenda_changed` (l'ordre
  doit lister chaque élément une fois), `too_many_items`, `no_manager_key`,
  `one_on_one_unreadable` (données stockées qui ne s'ouvrent pas : déplacées
  ou altérées) (409) ;
- `encryption_not_configured` (501).
