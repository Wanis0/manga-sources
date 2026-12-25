#!/bin/bash
# Compile les sources et met à jour la liste lue par l'app.
# Ne pas oublier d'augmenter "version" dans res/source.json, sinon l'app ne propose pas la mise à jour.
set -euo pipefail
cd "$(dirname "$0")"
for source in sources/*/; do
	(cd "$source" && aidoku package)
done
rm -rf liste
aidoku build sources/*/package.aix --output liste --name "Sources de Wanis0"
