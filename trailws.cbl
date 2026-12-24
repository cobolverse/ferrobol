       IDENTIFICATION DIVISION.
       PROGRAM-ID. TRAILWS.
      * Alphanumeric compares pad the shorter side with spaces: a
      * trailing line feed or tab is data, not padding.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 LF-CHAR                PIC X VALUE X"0A".
       01 TAB-CHAR               PIC X VALUE X"09".
       01 ONE-SPACE              PIC X VALUE SPACE.
       01 WORD                   PIC X(4) VALUE "ab".
       01 WORD-LF                PIC X(4) VALUE X"61620A20".
       PROCEDURE DIVISION.
           IF ONE-SPACE = LF-CHAR
               DISPLAY "space = LF"
           ELSE
               DISPLAY "space <> LF"
           END-IF
           IF ONE-SPACE = TAB-CHAR
               DISPLAY "space = TAB"
           ELSE
               DISPLAY "space <> TAB"
           END-IF
           IF WORD = "ab"
               DISPLAY "padded equal"
           END-IF
           IF WORD-LF = WORD
               DISPLAY "LF word = word"
           ELSE
               DISPLAY "LF word <> word"
           END-IF
           IF ONE-SPACE = SPACE
               DISPLAY "space = SPACE"
           END-IF
           STOP RUN.
