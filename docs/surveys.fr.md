# Module Questionnaires

Le module Questionnaires envoie des questionnaires d'équipe anonymes. Chaque personne
interrogée reçoit un lien par mail et répond sur une page hors de
l'application. Seul le manager qui a écrit un questionnaire le voit, avec ses
résultats.

## Activation

Renseignez `BOSCO_MODULES=...,surveys` (voir [modules](modules.fr.md)) et les
réglages de mail `SMTP_URL` et `SMTP_FROM` : le serveur refuse de démarrer sans
eux. Le lien « Questionnaires » de la barre latérale (section `#surveys`) n'apparaît
que si le module est activé.

## Écrans

- Liste de vos questionnaires, avec leur état (brouillon, ouvert, clos).
- Formulaire de brouillon : titre, langue (français ou anglais : le mail et la
  page de réponse), dernier jour facultatif, 1 à 20 questions et les
  destinataires. Une question est une échelle de 1 à 5, un choix parmi 2 à 6
  options, ou un texte libre. Les destinataires sont des personnes que vous
  gérez, choisies une à une ou en ajoutant tous les membres d'une équipe. Un
  questionnaire prend de 3 à 100 destinataires : le sélecteur le dit et refuse
  d'enregistrer au-delà de 100.
- Ouvrir : demande au moins 3 destinataires, sinon l'écran montre le refus
  (l'API répond 422 en dessous de 3 à l'ouverture, et au-dessus de 100).
  Clore et supprimer existent aussi ; supprimer efface les réponses.
- Détail : nombre de liens envoyés, de réponses et de réponses manquantes. Les
  résultats donnent par question la répartition des réponses, la moyenne pour
  les échelles et les textes libres dans un ordre aléatoire. Tant que le
  questionnaire est ouvert, seuls les nombres s'affichent, avec « Les résultats
  s’affichent une fois le questionnaire clos, avec 5 réponses minimum. » Les
  résultats apparaissent une fois le questionnaire clos avec au moins 5
  réponses, et par question qu'à partir de 5 réponses à cette question.
- « Envoyer un rappel à tous les destinataires » : envoie un nouveau lien à chaque
  destinataire, qu'il ait répondu ou non ; ceux qui ont déjà répondu peuvent
  l'ignorer. Au plus une fois toutes les 24 heures ; l'écran indique quand le
  suivant est possible. Le nouveau lien remplace l'ancien, qui cesse de
  fonctionner.
- Page d'accueil, « À traiter » : un questionnaire ouvert avec des réponses
  manquantes y apparaît, dans la carte des 1:1 quand career est actif, dans sa
  propre carte sinon.

## La page de réponse

`/s#<jeton>` est hors de l'application : pas de connexion, aucun autre écran.

- Le jeton est lu dans le fragment du lien, retiré de la barre d'adresse
  aussitôt, et envoyé uniquement dans le corps des requêtes, jamais dans un
  chemin ni dans l'URL.
- La page parle la langue du questionnaire.
- Un lien inconnu, déjà utilisé, expiré ou clos affiche la même page « ce lien
  ne fonctionne pas ».
- Une seule réponse, définitive ; on peut laisser des questions sans réponse.
- La page précise que le manager ne voit que des totaux, et seulement une fois le
  questionnaire clos avec au moins 5 réponses.
- L'historique global du navigateur garde quand même le lien ouvert en premier :
  ouvrez-le sur votre propre appareil. Un lien ne marche qu'une fois, et
  seulement jusqu'à la clôture du questionnaire.

La reconnexion Google silencieuse ne s'exécute jamais sur `/s`, et un jeton de
lien n'est jamais gardé comme section de retour (voir
[authentification](authentication.fr.md)).

## Anonymat

Une réponse est stockée sans destinataire ni date. L'application ne peut pas
relier une réponse à une personne ; qui lit directement la base le pourrait
encore, car la réponse et le lien utilisé sont écrits ensemble. Spécification :
`openwiki/modules/surveys.md`.
