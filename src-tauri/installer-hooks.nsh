; Hook uninstaller Larasan.
;
; Uninstaller bawaan Tauri menghapus folder pemasangan. Proyek pengguna dan
; data sengaja disimpan di luar folder itu (%APPDATA%\Larasan dan
; Documents\Larasan\www), jadi hook ini TIDAK menghapus apa pun: ia hanya
; memberi tahu pengguna di mana pekerjaannya berada.
!macro NSIS_HOOK_PREUNINSTALL
  ; /SD IDOK wajib: tanpa itu "setup.exe /S" menunggu klik yang tidak akan
  ; datang, dan pencopotan senyap menggantung.
  MessageBox MB_OK "Larasan keeps your work:$\r$\n$\r$\nProjects: $PROFILE\Documents\Larasan\www$\r$\nSettings, data and certificates: $APPDATA\Larasan$\r$\n$\r$\nThe uninstaller removes the Larasan program files and leaves those two folders behind, without the app that used them. That is why they live outside the program folder. Delete them yourself if you no longer need them." /SD IDOK
!macroend
