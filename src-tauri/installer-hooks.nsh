; Hook uninstaller Larasan.
;
; Uninstaller bawaan Tauri menghapus folder pemasangan. Proyek pengguna dan
; data sengaja disimpan di luar folder itu (%APPDATA%\Larasan dan
; Documents\Larasan\www), jadi hook ini TIDAK menghapus apa pun: ia hanya
; memberi tahu pengguna di mana pekerjaannya berada.
!macro NSIS_HOOK_PREUNINSTALL
  MessageBox MB_OK "Larasan keeps your work:$\r$\n$\r$\nProjects: $PROFILE\Documents\Larasan\www$\r$\nSettings, data and certificates: $APPDATA\Larasan$\r$\n$\r$\nUninstalling Larasan does not delete either folder. Delete them yourself if you no longer need them."
!macroend
