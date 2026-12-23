      * UNSTRING DELIMITED BY SPACE, the source among the receiving items too
       IDENTIFICATION DIVISION.
       PROGRAM-ID. UNSTRSP.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 S    PIC X(16) VALUE "ONE TWO THREE".
       01 T    PIC X(6).
       01 U    PIC X(6).
       01 V    PIC X(6).
       01 N    PIC 9(2) VALUE 0.
       PROCEDURE DIVISION.
       MAIN.
           UNSTRING S DELIMITED BY SPACE INTO T U V TALLYING IN N.
           DISPLAY "[" T "][" U "][" V "] " N.
           UNSTRING T DELIMITED BY SPACE INTO T.
           DISPLAY "[" T "]".
           STOP RUN.
