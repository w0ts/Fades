# What dmgbuild lays out (see make-dmg.sh). Needs -D app, icon and background.
import os

background = defines["background"]
icon = defines["icon"]
_app = defines["app"]
_name = os.path.basename(_app)
files = [(_app, _name)]
symlinks = {"Applications": "/Applications"}
icon_locations = {_name: (170, 196), "Applications": (490, 196)}
# No hide_extensions: it marks the app in a way that breaks its signature.

format = "UDZO"
filesystem = "HFS+"

# The window is 68 points taller than the image: 400 points of it show under
# macOS 26's title and tab bars, 440 under the plain title bar of older versions.
window_rect = ((200, 120), (660, 468))
default_view = "icon-view"
show_status_bar = show_tab_view = show_toolbar = show_pathbar = show_sidebar = False
icon_size = 112
text_size = 13
arrange_by = None
