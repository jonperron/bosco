# Plan de formation (module career)

Le plan de formation garde, pour chaque personne que vous managez, sa place
sur un parcours de carrière, ses évaluations, les compétences à développer et
ses formations, plus une enveloppe annuelle par équipe. Rien n'est chiffré
(voir `openwiki/modules/career.md`, section 4). L'API est sous
`/api/modules/career/` (voir `apps/api/openapi.json`) ; les écrans sont dans
[Écrans](#écrans).

Seul le manager actuel de la personne lit et écrit ses données (404 sinon).
Les budgets d'équipe n'appartiennent qu'au propriétaire de l'équipe.

## Écrans

Ils n'apparaissent que si le module career tourne.

**Page d'une personne, bouton « Plan de formation »** (à côté de « 1:1s »).
L'onglet a trois parties :

- Compétences à développer : le parcours de la personne (parcours, niveau
  actuel, niveau visé, date cible, avec un formulaire pour la placer sur un
  parcours ou le changer), puis les compétences à développer (compétence du
  parcours, niveau actuel vers cible, 1 à 5 points ; formulaire
  d'ajout/mise à jour, suppression).
- « Budget <année> » : pour l'année en cours, les totaux (alloué, dépensé,
  prévu) de chaque enveloppe d'équipe sur laquelle les formations de la
  personne sont imputées, en lecture seule. L'enveloppe d'une équipe qui
  n'est pas la vôtre le dit et n'affiche aucun total.
- Formations prévues : filtre Toutes / Prévue / En cours / Terminée, et
  un tableau (formation, type, compétence, quand (année), coût, statut,
  actions) avec « + Ajouter », Modifier, Supprimer, et « Confirmer » pour les
  brouillons (ils viennent du [constructeur de plan](plan-builder.fr.md)). Types : Cours,
  Conférence, Mentorat, En situation de travail. Saisissez le coût comme
  `1200` ou `1 200,50`, dans la devise de l'installation ; il est stocké en
  centimes. « Enveloppe d’équipe imputée » prend par défaut l'équipe de la personne
  quand elle est dans exactement une de vos équipes.

Une formation verrouillée (imputée à l'équipe d'un autre manager après un
transfert, voir Transfert) garde son coût, son statut et son année ; une
formation prévue peut passer sur l'une de vos équipes ; une formation
dépensée ne peut pas être supprimée, et le message d'erreur l'explique (409
`training_charge_locked`).

**Équipes.** Une équipe ouverte affiche « Budget de formation · <année> » avec
Année précédente et suivante, « Enveloppe de l’équipe <nom> », les montants
alloué, dépensé et prévu en trois tuiles, un avertissement avec le dépassement
quand dépensé plus prévu excède l'alloué (aucun si rien n'est alloué ou si les
montants sont égaux), une ligne de source, et un formulaire pour fixer le
montant alloué. Seul le manager de l'équipe voit les équipes ; l'API refuse
tous les autres.

**Page d'une personne, bouton « Profil »** (à côté de « 1:1 » et « Plan de formation »).
La section carrière de la personne : les niveaux de son parcours avec le
niveau actuel et le niveau visé marqués (lecture seule : le positionnement
s'édite toujours dans le plan de formation, qu'un bouton ouvre), l'historique
(une ligne par objectif atteint, du plus récent au plus ancien, avec un bouton vers l'onglet Objectifs) et « Données
de cette fiche » (nombre de 1:1, d'objectifs et d'actions de formation). Il
n'y a pas encore d'onglet Profil du socle : la section est son propre
interrupteur sur la page de la personne.

Pas encore à l'écran : les évaluations et les écrans du constructeur de plan,
l'éditeur de parcours.

## Routes

- `people/:personId/placement` : `GET`, `PUT`, `DELETE`. Le parcours de la
  personne, son niveau actuel, un niveau cible et une date cible optionnels.
- `people/:personId/assessments` : `GET` ; `PUT`/`DELETE` sur
  `/:competencyId`. Une évaluation par personne et par compétence : la
  nouvelle remplace la précédente, sans historique. Elle contient le niveau
  auto-évalué (tel que vous le saisissez), le niveau du manager (1 à 5) et la
  date.
- `people/:personId/skills` : `GET` ; `PUT`/`DELETE` sur `/:competencyId`. Une
  compétence à développer : niveau actuel, niveau cible, brouillon.
- `people/:personId/training-items` : `GET`, `POST` ; `PUT`/`DELETE` sur
  `/:id`. Un titre, un type (`course`, `conference`, `mentoring`,
  `on_the_job`), une compétence optionnelle, un texte libre « quand », un coût
  optionnel, un statut (`planned`, `in_progress`, `done`), un brouillon et
  l'année budgétaire `year`.
- `people/:personId/profile` : `GET`, lecture seule. Le nombre de 1:1 de la
  personne (ceux que vous pouvez lire, comme dans la liste des 1:1),
  d'objectifs (toutes années) et d'actions de formation (brouillons
  compris ; les nombres sont exacts), et les 50 lignes d'historique les plus
  récentes des objectifs atteints, du plus récent
  au plus ancien. Ne stocke rien ; réservé au manager actuel de la personne
  (404 sinon). Les lignes « niveau modifié » ne sont pas servies :
  `career_placement` ne garde pas d'historique.
- `teams/:teamId/budgets/:year` : `GET`, `PUT`. L'enveloppe allouée à une
  équipe pour une année, avec les totaux ci-dessous.

Les montants sont en centimes de la devise de l'installation,
`BOSCO_CURRENCY` (voir [installation](install.fr.md)).

## Totaux du budget

Pour une équipe et une année, calculés à chaque lecture :

- dépensé : les coûts des formations hors brouillon `done` ou `in_progress`,
  imputées à l'équipe pour cette année ;
- prévu : les coûts des formations hors brouillon `planned`.

Les brouillons ne comptent dans aucun des deux.

## L'enveloppe d'équipe d'un coût

Un coût doit être imputé à l'une de vos équipes : sans enveloppe d'équipe,
l'API répond 400 `budget_team_required`. Si la requête omet l'équipe, la
formation garde l'équipe enregistrée ; une nouvelle formation prend par
défaut l'unique équipe de la personne parmi les vôtres, s'il y en a
exactement une. Une équipe que vous nommez doit être la vôtre (404
`team_not_found`). Une formation sans coût n'est imputée à aucune équipe.

## Transfert

Les données suivent la personne : le nouveau manager les lit et les modifie.
Une formation peut rester imputée à l'équipe de l'ancien manager après un
transfert. Tant que l'équipe enregistrée n'est pas l'une des vôtres, la
formation lui est verrouillée : un enregistrement doit laisser inchangés le
coût, le statut, l'année et le brouillon (effacer le coût compte comme un
changement), sinon l'API répond 409 `training_charge_locked` ; titre, type,
compétence et échéance restent modifiables. Nommer l'une de vos équipes
réimpute la formation à cette équipe, et tous les champs redeviennent libres,
mais seulement tant qu'elle n'est pas dépensée (brouillon ou `planned`) ; une
formation en cours ou terminée reste sur l'équipe qui l'a dépensée (409).
Supprimer une formation dépensée imputée à une équipe qui n'est pas la vôtre
est refusé (409 `training_charge_locked`) ; une formation prévue ou en
brouillon peut être supprimée. Le nouveau manager ne peut pas déplacer les
totaux budgétaires d'une autre équipe ; l'argent dépensé reste à l'équipe qui
l'a dépensé.

## Suppression de ce qui est utilisé

Un parcours, un niveau ou une compétence encore utilisé par ces données ne
peut pas être supprimé (409) : `path_in_use` (personnes placées dessus,
évaluées ou en formation), `level_in_use` (placées à ce niveau ou le visant),
`competency_in_use` (évaluations, compétences à développer ou formations qui
la nomment). Voir [parcours de carrière](career-paths.fr.md).

## Codes d'erreur

404 : `placement_not_found`, `assessment_not_found`, `skill_not_found`,
`training_item_not_found`, `team_not_found`, `person_not_managed` ;
400 : `budget_team_required`, `invalid_year` ; 409 : `too_many_training_items`
(500 par personne), `training_charge_locked`, `path_in_use`, `level_in_use`,
`competency_in_use`.

## RGPD

L'export de la personne contient `placement`, `assessments`, `skillsToGrow` et
`trainingItems` ; effacer la personne les supprime. Les budgets d'équipe ne
sont pas des données personnelles : ils ne sont ni exportés ni effacés. La
couverture RGPD de l'ensemble du module est dans [career](career.fr.md)
(export et effacement).
