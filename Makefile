# Fades: day-to-day targets (macOS).

.PHONY: run build

# Build release, sign, quit a running development copy cleanly, start the new one.
run:
	python3 scripts/clean_builds.py --daily target worktrees/*/target || echo "clean-builds: failed, the build goes on" >&2
	sh scripts/run.sh

# Release build only (nothing is started or quit).
build:
	python3 scripts/clean_builds.py --daily target worktrees/*/target || echo "clean-builds: failed, the build goes on" >&2
	git submodule update --init vendor/dn2-wishes
	nice -n 19 cargo build --release -p fades-app --bin Fades -j 6
