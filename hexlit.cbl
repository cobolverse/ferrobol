       IDENTIFICATION DIVISION.
       PROGRAM-ID. HEXLIT.
      * Hex literal (X'..') smoke test: literals are true storage bytes.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 MSG         PIC X(11) VALUE "HELLO WORLD".
       01 B1          PIC X(4).
       01 B2          PIC X(5).
       01 HV          PIC X(4) VALUE X'4A6F6E2E'.
       PROCEDURE DIVISION.
       MAIN.
           DISPLAY MSG
           DISPLAY X'4A6F686E21'
           MOVE X'4A6F686E' TO B1
           DISPLAY B1
           IF B1 = "John"
               DISPLAY "EQ"
           END-IF
           MOVE HV TO B2
           DISPLAY B2
           STRING X'574F524C44' DELIMITED BY SIZE
                  "-" DELIMITED BY SIZE
                  X'21' DELIMITED BY SIZE
                  INTO B2
           .
           DISPLAY B2
           DISPLAY MSG "," X'20414C534F'
           STOP RUN.
