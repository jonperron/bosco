# Chiffrement par enveloppe pour les auteurs de modules

> Document provisoire — `@bosco/crypto` est la première étape du lot 6. Il
> ne contient que la cryptographie : ni stockage, ni intégration NestJS, ni
> routes pour l'instant ; elles arrivent dans les étapes suivantes du lot.

bosco s'adresse aux seuls managers : les collaborateurs ne se connectent
jamais. Les données privées d'un manager (d'abord les notes d'entretien
individuel) sont chiffrées avec une clé qui lui est propre. Ce guide décrit
le schéma et l'API qu'un module utilise.

## Le schéma

- La **clé maître de l'installation** (KEK, 32 octets) chiffre une **clé de
  données par manager**. La clé maître ne chiffre jamais les données
  elles-mêmes.
- Les données sont scellées avec **XChaCha20-Poly1305**, sous un nonce
  aléatoire de 24 octets.
- Les données associées lient l'**identifiant du propriétaire** et
  l'**usage** (`purpose`). Mettez l'identifiant de l'enregistrement dans
  l'usage, par exemple `one-on-one-note:<id>` : un chiffré déplacé vers une
  autre ligne, ou vers un autre manager, ne se déchiffre plus.
- Chaque valeur stockée commence par un **octet de version** (actuellement
  `2`), pour que les formats futurs restent lisibles :
  - clé enveloppée : `version || nonce || XChaCha20-Poly1305(clé de données ||
clé publique de recouvrement)`, liée à l'identifiant du propriétaire ;
  - clé de recouvrement : `version || crypto_box_seal(clé de données || ownerId)` ;
  - chiffré : `version || nonce || XChaCha20-Poly1305(texte clair)`.

## L'API

- `generateMasterKey()` renvoie une nouvelle clé maître de 32 octets.
- `generateManagerKey(masterKey, ownerId)` crée une paire de clés de
  recouvrement pour le manager et renvoie
  `{ wrappedKey, recoveryKey, recoveryPrivateKey }`. Stockez `wrappedKey` et
  `recoveryKey`. `recoveryPrivateKey` est remise au manager une seule fois,
  puis effacée : ne la stockez ni ne la journalisez jamais.
- `encrypt(plaintext, wrappedKey, masterKey, { ownerId, purpose })` et
  `decrypt(ciphertext, wrappedKey, masterKey, { ownerId, purpose })`. Le
  texte clair renvoyé par `decrypt` appartient à l'appelant : effacez-le avec
  `fill(0)` après usage.
- `rewrapManagerKey(wrappedKey, ownerId, oldMasterKey, newMasterKey)` fait
  tourner la clé maître : la clé de données est ré-enveloppée, les données
  ne bougent pas. Une clé déjà enveloppée sous la nouvelle clé maître est
  renvoyée telle quelle : une rotation interrompue se reprend en la
  relançant sur tous les managers. Gardez l'ancien fichier de clé maître
  jusqu'à ce que cette passe ait réussi.
- `rotateManagerKey(wrappedKey, masterKey, ownerId, items)` fait tourner la
  clé d'un manager : chaque `{ ciphertext, purpose }` fourni
  est déchiffré puis rechiffré sous une nouvelle clé de données, tout ou
  rien. La nouvelle clé de données est scellée pour la clé publique liée dans
  `wrappedKey` : la clé de recouvrement du manager reste valable. Stockez la nouvelle clé enveloppée, la clé de recouvrement et tous
  les chiffrés renvoyés dans **une seule transaction**.
- `recoverManagerKey(recoveryKey, ownerId, recoveryPrivateKey, masterKey,
verify)` : voir plus bas. L'appelant efface ensuite la clé privée.
- `loadMasterKeyFromFile()` lit la clé maître dans le fichier désigné par
  `BOSCO_MASTER_KEY_FILE` ; un fichier de plus de 256 octets est refusé.
- Toute erreur lève une `CryptoError`, dont le message ne contient jamais de
  clé.

## Décisions

- **La clé maître est un fichier monté dans le conteneur**, désigné par
  `BOSCO_MASTER_KEY_FILE`. Il contient les 32 octets en base64 standard, par
  exemple la sortie de `openssl rand -base64 32`.
- **Chaque manager a sa propre clé de secours.** `generateManagerKey` crée
  une paire de clés par manager. La clé publique est stockée dans
  `wrappedKey`, sous la clé maître : qui peut écrire en base ne peut pas la
  remplacer avant une rotation. La clé privée n'est remise qu'au manager,
  une seule fois. Personne d'autre que le manager ne peut recouvrer sa clé,
  et sa clé de secours ne donne accès à ses notes à personne d'autre. Si le
  fichier de clé maître est perdu, chaque manager recouvre avec sa propre
  clé ; un manager qui a perdu la sienne perd ses notes définitivement. Qui
  détient la clé maître peut toujours tout lire via `wrappedKey`. Une boîte
  scellée ne prouve pas qui l'a scellée : `recoverManagerKey` exige donc un
  chiffré existant du propriétaire en `verify`, afin qu'une clé de
  recouvrement implantée soit refusée. Choisissez-en un écrit avant la
  falsification supposée (le plus ancien, par exemple) : qui peut écrire en
  base pourrait implanter un chiffré assorti à côté d'une clé de
  recouvrement implantée. Un propriétaire sans chiffré n'a rien à recouvrer :
  générez-lui plutôt une nouvelle clé de manager. L'encodage de la clé privée
  pour une personne, son stockage et l'interface arrivent au lot 7.
- **Quand une personne change de manager, les notes d'entretien sont
  archivées, pas transférées.** Aucune fonction de transfert n'existe.

## Limites

- L'effacement mémoire est au mieux en JavaScript : les chaînes et les
  copies dans le tas WASM ne peuvent pas être effacées. Préférez un
  `Uint8Array` à une chaîne pour le texte clair.
- Un module ne lit jamais les tables d'un autre module, ni directement les
  tables de clés : l'accès passe par l'API contrat du socle (lot 7).
