      * Storing COMP-3 items: the sign and pad nibbles are not digits. The
      * native backend divided by whatever lay before its powers of ten.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. PACKPAD.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 P1   PIC 99 USAGE PACKED-DECIMAL VALUE 1.
       01 P2   PIC S9(3) USAGE COMP-3 VALUE -1.
       01 Q    PIC 9(4) VALUE 932.
       01 I    PIC 9(5) VALUE 0.
       01 J    PIC 9(5) VALUE 0.
       01 T    PIC X(6) VALUE "LINE".
       01 U    PIC X(20) VALUE "BALANCE".
       PROCEDURE DIVISION.
       MAIN.
           PERFORM UNTIL I > 8
               MULTIPLY Q BY P1
               MULTIPLY 3 BY P2
               DISPLAY P1 " " P2
               ADD 1 TO I
           END-PERFORM.
           DISPLAY T U.
      * the last literal: its zero bytes come just before the powers
           MOVE LOW-VALUE TO U.
           STOP RUN.
