       IDENTIFICATION DIVISION.
       PROGRAM-ID. EXTEND.
      * OPEN EXTEND writes after what the file holds (issue 27, F11).
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT F1 ASSIGN TO "extend.dat"
               ORGANIZATION IS LINE SEQUENTIAL.
       DATA DIVISION.
       FILE SECTION.
       FD F1.
       01 R1 PIC X(5).
       WORKING-STORAGE SECTION.
       01 EOF-FLAG PIC X VALUE "N".
       PROCEDURE DIVISION.
           OPEN OUTPUT F1. MOVE "FIRST" TO R1. WRITE R1. CLOSE F1.
           OPEN EXTEND F1. MOVE "ADDED" TO R1. WRITE R1. CLOSE F1.
           OPEN EXTEND F1. MOVE "THIRD" TO R1. WRITE R1. CLOSE F1.
           OPEN INPUT F1.
           PERFORM UNTIL EOF-FLAG = "Y"
               READ F1
                   AT END MOVE "Y" TO EOF-FLAG
                   NOT AT END DISPLAY R1
               END-READ
           END-PERFORM.
           CLOSE F1.
           STOP RUN.
