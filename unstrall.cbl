      * UNSTRING ... DELIMITED BY ALL (issue #3): a run of the delimiter
      * is one delimiter.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. UNSTRALL.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 S PIC X(14) VALUE "AB  CD   EF".
       01 T PIC X(14) VALUE "1,,2,3,,,4".
       01 A PIC X(4).
       01 B PIC X(4).
       01 C PIC X(4).
       01 D PIC X(4).
       01 N PIC 99.
       PROCEDURE DIVISION.
           UNSTRING S DELIMITED BY ALL SPACE INTO A B C
               TALLYING IN N END-UNSTRING
           DISPLAY A "|" B "|" C "|" N
           MOVE 0 TO N
           UNSTRING T DELIMITED BY ALL "," INTO A B C D
               TALLYING IN N END-UNSTRING
           DISPLAY A "|" B "|" C "|" D "|" N
           MOVE 0 TO N
           UNSTRING T DELIMITED BY "," INTO A B C D
               TALLYING IN N END-UNSTRING
           DISPLAY A "|" B "|" C "|" D "|" N
           MOVE "  X  Y" TO S
           UNSTRING S DELIMITED BY ALL SPACE INTO A B C
           END-UNSTRING
           DISPLAY A "|" B "|" C "|"
           STOP RUN.
