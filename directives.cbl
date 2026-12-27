      $SET CONSTANT FLAVOR(2)
      $SET CONSTANT KIND "B"
      * Micro Focus $SET CONSTANT and $IF / $ELSE / $END (issue #27, S11).
       IDENTIFICATION DIVISION.
       PROGRAM-ID. DIRECTIVES.
       PROCEDURE DIVISION.
      $IF FLAVOR = 2
           DISPLAY "TWO".
      $IF KIND = "A"
           DISPLAY "KIND A".
      $ELSE
           DISPLAY "KIND NOT A".
      $END
      $ELSE
           DISPLAY "OTHER".
      $END
      $IF MISSING DEFINED
           DISPLAY "MISSING".
      $END
      $IF MISSING NOT DEFINED
           DISPLAY "NO MISSING".
      $END
           STOP RUN.
