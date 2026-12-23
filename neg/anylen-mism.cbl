       IDENTIFICATION DIVISION.
       PROGRAM-ID. ANYMISM.
      * ferrobol sizes an ANY LENGTH parameter at compile time, so every
      * call must pass the same length
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A PIC X(4).
       01 B PIC X(5).
       PROCEDURE DIVISION.
           CALL 'SHOW' USING A
           CALL 'SHOW' USING B
           STOP RUN.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. SHOW.
       DATA DIVISION.
       LINKAGE SECTION.
       01 LK PIC X ANY LENGTH.
       PROCEDURE DIVISION USING LK.
           DISPLAY LK
           GOBACK.
