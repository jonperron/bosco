# Module Budget

Le module Budget garde le budget annuel de chaque équipe que vous possédez :
ce qui a été alloué, et ce qui est prévu ou dépensé, sur trois lignes
(effectifs, licences, dépenses). Seul le propriétaire d'une équipe voit son
budget.

## Activation

Renseignez `BOSCO_MODULES=...,budget` (voir [modules](modules.fr.md)). Les
routes sont sous `/api/modules/budget/`, pour les managers connectés.

## Ce qu'il contient

Une allocation par équipe, année et ligne (`headcount`, `licences`,
`expenses`), et trois sortes de lignes :

- Postes ouverts : `title` (1 à 200 caractères), mois de début, un coût annuel
  estimé du poste (jamais le salaire d'une personne), un état (ouvert,
  pourvu, annulé).
- Licences : `name` (1 à 200), `vendor` (0 à 200), `seats` (1 à 100000), coût
  unitaire, facturation `monthly` ou `yearly`, date de renouvellement
  facultative. Coût annuel = places x coût unitaire x 12 (mensuel) ou x 1
  (annuel).
- Dépenses : date, `label` (1 à 200), montant, et une `category` libre (0 à 60
  caractères).

Les montants sont des centimes entiers dans la devise de l'installation, de 0 à
moins de 10^12. Les années vont de 2000 à 2100. Les lignes sont stockées en
clair dans le schéma du module.

## Droits

Seul le propriétaire d'une équipe lit ou écrit son budget. Une équipe d'un
autre manager, ou une de ses lignes, répond 404 (`team_not_found`, ou
`position_not_found`, `licence_not_found`, `expense_not_found`).

## API

Sous `/api/modules/budget` :

- `GET overview?team=&year=` ;
- `PUT allocations` ;
- `GET`, `POST`, `PATCH {id}`, `DELETE {id}` sur `positions`, `licences` et
  `expenses` (les listes prennent `team` et `year`). `PATCH` accepte
  n'importe quel sous-ensemble de champs ; `teamId` est refusé.
- `GET licences?renewingFrom=&renewingTo=` : les licences qui se renouvellent
  dans cette fenêtre, sur toutes vos équipes, pour la page d'accueil. Les deux
  jours sont inclus ; la fenêtre fait 366 jours au plus.

## Règles de la vue d'ensemble

Par équipe et année, pour chaque ligne : alloué (0 si non défini), utilisé, et
reste = alloué - utilisé (il peut être négatif).

- Effectifs utilisés : le coût annuel des postes ouverts et pourvus qui
  commencent dans l'année. C'est une estimation, sans prorata par mois.
- Licences utilisées : le coût annuel des licences de l'année.
- Dépenses utilisées : la somme des dépenses de l'année.
- `expenseCategories` : les catégories déjà utilisées par l'équipe, pour en
  suggérer une.

## Formation

La formation reste dans [career](career.fr.md), avec son propre budget. La page
Budget y renvoie par un lien et n'affiche aucun montant de formation.

## Passation et RGPD

- Aucune ligne ne nomme une personne : l'export n'a pas de section budget.
- Effacer un manager supprime les lignes qu'il a écrites. Un texte libre qui
  nomme quelqu'un n'est pas effacé.
- Une équipe ne change jamais de propriétaire dans le cœur : rien à passer.
- Pas de purge, pas de jobs.

La page web est documentée avec la tranche web.
