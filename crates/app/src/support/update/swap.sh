#!/bin/sh
# Puts an app's update in place once the app has quit, then starts it.
# Run detached by the app (support/update/mac.rs), never by hand.
#
#   swap.sh <pid> <app> <update> <aside> <trash> <keep> <opener> <log>
#
# <app> is renamed to <aside> first, in the same folder, so the old copy is
# never deleted: once <update> is in its place, the old copy goes to <trash>
# (or to <keep> when that name is taken or the move fails). If the update
# cannot be put in place, the old copy is put back. Either way <opener>
# starts whatever copy is at <app>.

pid=$1 app=$2 update=$3 aside=$4 trash=$5 keep=$6 opener=$7 log=$8
exec >>"$log" 2>&1
echo "$(date): waiting for $pid to quit"

tries=0
while kill -0 "$pid" 2>/dev/null; do
	tries=$((tries + 1))
	if [ "$tries" -gt 600 ]; then
		echo "the app did not quit within a minute: nothing replaced"
		exit 1
	fi
	sleep 0.1
done

if [ ! -d "$update" ]; then
	echo "no update at $update: nothing replaced"
	"$opener" "$app"
	exit 1
fi
if [ -e "$aside" ] && ! rm -rf "$aside"; then
	echo "cannot clear $aside: nothing replaced"
	"$opener" "$app"
	exit 1
fi
if ! mv "$app" "$aside"; then
	echo "cannot move $app aside: nothing replaced"
	"$opener" "$app"
	exit 1
fi
if ! mv "$update" "$app"; then
	echo "cannot put the update in place: the old copy is put back"
	mv "$aside" "$app"
	"$opener" "$app"
	exit 1
fi

if [ -e "$trash" ] || ! mv "$aside" "$trash" 2>/dev/null; then
	mkdir -p "$(dirname "$keep")"
	if ! mv "$aside" "$keep"; then
		echo "the old copy stays at $aside"
	fi
fi
echo "updated: starting $app"
"$opener" "$app"
