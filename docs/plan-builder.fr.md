# Constructeur de plan (module career)

Le constructeur de plan transforme une analyse d'écarts en plan enregistré
pour une personne : compétences à développer, formations et un point d'ordre
du jour de 1:1. Cette page couvre l'API ; les écrans suivent. Seul le manager
actuel de la personne l'utilise (404 sinon). Voir aussi le
[plan de formation](training-plan.fr.md).

## Analyse d'écarts

`GET /api/modules/career/people/:personId/plan-builder/gap?pathId&currentLevelId&targetLevelId`

Une ligne par compétence du parcours, dans l'ordre du parcours : `selfLevel`,
`managerLevel`, `assessedOn`, `expectedLevel` au niveau cible,
`gap = expectedLevel - min(selfLevel, managerLevel)`, et `talkItThrough`
quand les niveaux auto et manager diffèrent d'au moins 1. `currentLevelId`
doit être sur le parcours et est renvoyé tel quel ; il ne change pas les
chiffres.

Une compétence sans évaluation, ou sans niveau attendu à la cible, a
`gap: null` et ne peut pas être choisie. Évaluez-la d'abord avec
`PUT people/:personId/assessments/:competencyId` (voir
[plan de formation](training-plan.fr.md)).

## Enregistrer

`POST /api/modules/career/people/:personId/plan-builder` avec `pathId`,
`currentLevelId`, `targetLevelId`, `competencyIds` (0 à 4, uniques),
`trainingItems` (0 à 20, les champs d'une formation sans `draft`) et
`agendaText` (1 à 500). Réponse 201 : `skills`, `trainingItems`,
`oneOnOneId`, `agendaItemId`.

Tout est vérifié d'abord, puis écrit dans une seule transaction ; un refus
n'écrit rien.

- Les compétences choisies deviennent des brouillons : niveau actuel =
  min(auto, manager), cible = niveau attendu. Une compétence déjà présente,
  même confirmée, est remplacée et redevient un brouillon.
- Les formations sont insérées en brouillon, avec les contrôles de
  `POST training-items`.
- Un point d'ordre du jour (source `plan_builder`) est ajouté à votre 1:1 en
  cours ou prochain : votre 1:1 actif le plus proche avec la personne,
  planifié à partir du début d'aujourd'hui (fuseau de la base), sinon un
  nouveau 1:1 planifié maintenant.
- Le texte est chiffré avec votre clé avant toute écriture.

L'enregistrement n'est pas idempotent : un second enregistrement met à jour
les mêmes compétences, ajoute à nouveau les formations et un second point
d'ordre du jour. L'écran doit désactiver le bouton pendant l'envoi. Deux
enregistrements concurrents sans 1:1 peuvent chacun en créer un.

## Codes d'erreur

409 : `skill_not_pickable` (hors parcours, ou sans écart positif),
`too_many_training_items`, `too_many_items` (ordre du jour du 1:1 plein),
`one_on_one_read_only` (transmis entre-temps), `no_manager_key` ; 404 :
`team_not_found`, `competency_not_found` ; 400 : `budget_team_required` ;
501 : `encryption_not_configured`.

## RGPD

Aucune nouvelle donnée : l'export et l'effacement couvrent déjà les
compétences, les formations et les points d'ordre du jour des 1:1.
