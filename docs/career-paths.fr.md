# Parcours de carrière (module career)

Les parcours sont partagés par toute l'installation : tout manager connecté
les lit et les modifie. Ils ne sont pas chiffrés (ils décrivent des rôles,
pas des personnes). Cette tranche est uniquement l'API, sous
`/api/modules/career/` (voir `apps/api/openapi.json`) ; les écrans viennent
plus tard.

## Contenu d'un parcours

- Un parcours a des niveaux et des compétences ordonnés (nom, court indice).
- Une cellule de la matrice relie un niveau et une compétence : un niveau
  attendu de 1 à 5 et une description.
- Routes : career-paths (liste, création, lecture, renommage, suppression) ;
  niveaux et compétences (ajout, renommage, réordonnancement, suppression) ;
  cellules de la matrice (lecture, création ou mise à jour).
- Chaque modification enregistre `edited_by` et `edited_at` sur la ligne
  modifiée et sur son parcours.
- Supprimer un niveau ou une compétence supprime ses cellules ; supprimer un
  parcours supprime tout son contenu.

## Limites

200 parcours ; 20 niveaux et 100 compétences par parcours. Nom 200
caractères, indice 500, description 2000.

## Écritures

Corps validés et limite d'écriture par compte (429). Les erreurs portent des
codes stables : `path_not_found`, `level_not_found`, `competency_not_found`,
`cell_not_found`, `order_changed` (l'ordre envoyé est périmé),
`too_many_paths`, `too_many_levels`, `too_many_competencies`, et `path_busy`
(503 avec l'en-tête `Retry-After` : une autre modification du parcours est en
cours, réessayez).

## Suppression de ce qui est utilisé

Un parcours, un niveau ou une compétence encore utilisé ne peut pas être
supprimé (409) : `path_in_use`, `level_in_use`, `competency_in_use`. Voir
[plan de formation](training-plan.fr.md).

## RGPD

Le hook d'export du module liste les lignes qu'une personne a modifiées en
dernier (`edited_by`). Quand ce manager est effacé, les parcours restent et
`edited_by` passe à null : `editedBy` peut être null dans les réponses des
parcours.
