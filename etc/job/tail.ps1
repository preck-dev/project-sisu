# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

  # Part 3: one tab, 20 page changes, then rest: what stays of the left pages.
  $pages = 'www.amazon.com/gp/bestsellers/', 'open.spotify.com/search', 'www.amazon.com/gp/new-releases/', 'open.spotify.com/', 'www.amazon.com/'
  Mem 'pages-1'; Report 'one-1.tsv'
  foreach ($i in 1..20) {
    $before = Title; Go $pages[($i - 1) % $pages.Count]; Start-Sleep 10; Wheel 10; Start-Sleep 3; Wheel 10; Start-Sleep 6
    "CHANGE $i '$before' -> '$(Title)'"
    Mem "change-$i"
  }
  Start-Sleep 60
  Mem 'rested'; Report 'one-end.tsv'; Screen 'screen-one'
