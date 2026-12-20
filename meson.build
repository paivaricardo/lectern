# SPDX-FileCopyrightText: 2019 Bilal Elmoussaoui
# SPDX-FileCopyrightText: 2024-2026 Alessio Biancalana <alessio@dottorblaster.it>
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: X11 AND Apache-2.0 AND GPL-3.0-or-later

project(
  'lectern',
  'rust',
  version: '0.1.0',
  meson_version: '>= 0.59',
  license: 'GPL-3.0-or-later',
)

i18n = import('i18n')
gnome = import('gnome')

base_id = 'io.github.paivaricardo.Lectern'

dependency('glib-2.0', version: '>= 2.66')
dependency('gio-2.0', version: '>= 2.66')
dependency('gtk4', version: '>= 4.0.0')

find_program('glib-compile-resources')
glib_compile_schemas = find_program('glib-compile-schemas')
desktop_file_validate = find_program('desktop-file-validate', required: false)
appstreamcli = find_program('appstreamcli', required: false)
cargo = find_program('cargo')

version = meson.project_version()

prefix = get_option('prefix')
bindir = prefix / get_option('bindir')
localedir = prefix / get_option('localedir')

datadir = prefix / get_option('datadir')
pkgdatadir = datadir / meson.project_name()
iconsdir = datadir / 'icons'
podir = meson.project_source_root() / 'po'
gettext_package = meson.project_name()

if get_option('profile') == 'development'
  profile = 'Devel'
  vcs_tag = run_command('git', 'rev-parse', '--short', 'HEAD', check: false).stdout().strip()
  if vcs_tag == ''
    version_suffix = '-devel'
  else
    version_suffix = '-@0@'.format(vcs_tag)
  endif
  application_id = '@0@.@1@'.format(base_id, profile)
else
  profile = ''
  version_suffix = ''
  application_id = base_id
endif

meson.add_dist_script(
  'build-aux/dist-vendor.sh',
  meson.project_build_root() / 'meson-dist' / meson.project_name() + '-' + version,
  meson.project_source_root()
)

if get_option('profile') == 'development'
  # Setup pre-commit hook for ensuring coding style is always consistent
  message('Setting up git pre-commit hook..')
  run_command('cp', '-f', 'hooks/pre-commit.hook', '.git/hooks/pre-commit', check: false)
endif

subdir('data')
subdir('po')
subdir('crates/lectern-gtk/src')

# The portable reader (TAR-087): the page and foliate-js, read by the app from
# PKGDATADIR. Whatever is added to reader/ is installed, with no list to keep,
# except what only the tests and the developers read: reader/tests/, and the
# examples and the numbers of the protocol (TAR-089).
install_subdir(
  'reader',
  install_dir: pkgdatadir,
  exclude_directories: ['tests', 'protocol'],
  exclude_files: ['PROTOCOL.md'],
)

# The license texts travel with the app, as the Apache-2.0 (section 4a) and
# the GTK Rust template's X11 license ask of every copy. Keep the list in step
# with LICENSES/.
install_data(
  'COPYING',
  'LICENSES/Apache-2.0.txt',
  'LICENSES/CC0-1.0.txt',
  'LICENSES/GPL-3.0-or-later.txt',
  'LICENSES/LicenseRef-sublimehq-Packages.txt',
  'LICENSES/MIT.txt',
  'LICENSES/OFL-1.1.txt',
  'LICENSES/Unlicense.txt',
  'LICENSES/X11.txt',
  install_dir: datadir / 'licenses' / application_id,
)

# The copyright notices of the syntaxes of the reader's language pack, which
# the licenses above ask to keep. Made by build-aux/syntax-pack/; a test of the
# core fails if a syntax has no notice in it, or its license is not in the list
# above.
install_data(
  'crates/lectern-core/src/reader/syntaxes-notices.txt',
  install_dir: datadir / 'licenses' / application_id,
)

# The same for the seven fonts of the reader (TAR-093): the notices here, and the
# text of each font's own license in fonts/, which the Flatpak manifests install
# with the fonts themselves (build-aux/fonts-manifest.py).
install_data(
  'crates/lectern-core/src/reader/fonts/notices.txt',
  install_dir: datadir / 'licenses' / application_id,
  rename: 'fonts-notices.txt',
)

gnome.post_install(
  gtk_update_icon_cache: true,
  glib_compile_schemas: true,
  update_desktop_database: true,
)
